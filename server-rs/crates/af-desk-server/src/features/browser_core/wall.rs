use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::{Host, Url};

use super::policy::BrowserTool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallKind {
    Interstitial,
    Captcha,
    SignIn,
    TwoFactor,
}

impl WallKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interstitial => "interstitial",
            Self::Captcha => "captcha",
            Self::SignIn => "sign_in",
            Self::TwoFactor => "two_factor",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallResolveAction {
    Finish,
    Abort,
}

impl WallResolveAction {
    pub fn parse(raw: &str) -> Result<Self, WallGuardError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "finish" => Ok(Self::Finish),
            "abort" => Ok(Self::Abort),
            other => Err(WallGuardError::InvalidResolveAction {
                action: other.to_string(),
            }),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Finish => "finish",
            Self::Abort => "abort",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallTerminalState {
    Done,
    Cancelled,
}

impl WallTerminalState {
    pub const fn as_run_state(self) -> &'static str {
        match self {
            Self::Done => "DONE",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub const fn as_resolve_outcome(self) -> &'static str {
        match self {
            Self::Done => "DONE",
            Self::Cancelled => "ABORTED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallResolution {
    pub action: WallResolveAction,
    pub terminal_state: WallTerminalState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WallDetectionInput<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    pub html: &'a str,
    pub has_password_field: bool,
    pub has_otp_field: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WallDetection {
    pub kind: WallKind,
    pub signal: String,
    pub site_etld1: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WallGuardError {
    #[error("blocked_by_human_wall ({kind}): {signal}")]
    BlockedByHumanWall { kind: String, signal: String },
    #[error("run_state_not_waiting_human_wall: {state}")]
    NotWaitingHumanWall { state: String },
    #[error("run_already_terminal: {state}")]
    RunAlreadyTerminal { state: String },
    #[error("invalid_wall_resolve_action: {action}")]
    InvalidResolveAction { action: String },
}

impl WallGuardError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::BlockedByHumanWall { .. } => "blocked_by_human_wall",
            Self::NotWaitingHumanWall { .. } => "not_waiting_human_wall",
            Self::RunAlreadyTerminal { .. } => "run_already_terminal",
            Self::InvalidResolveAction { .. } => "invalid_wall_resolve_action",
        }
    }
}

pub struct WallDetector;

impl WallDetector {
    pub fn detect(input: &WallDetectionInput<'_>) -> Option<WallDetection> {
        let url = input.url.to_ascii_lowercase();
        let title = input.title.to_ascii_lowercase();
        let text = input.text.to_ascii_lowercase();
        let html = input.html.to_ascii_lowercase();
        let site_etld1 = extract_site_etld1(input.url);

        let make = |kind: WallKind, signal: &str, message: &str| WallDetection {
            kind,
            signal: signal.to_string(),
            site_etld1: site_etld1.clone(),
            message: message.to_string(),
        };

        if let Some(sig) = find_match(
            &[&url, &html],
            &[
                ("g-recaptcha", "dom:g-recaptcha"),
                ("recaptcha/api.js", "script:recaptcha"),
                ("h-captcha", "dom:h-captcha"),
                ("hcaptcha.com/1/api.js", "script:hcaptcha"),
                ("cf-turnstile", "dom:cf-turnstile"),
                ("challenges.cloudflare.com", "url:cloudflare-challenge"),
                ("/cdn-cgi/challenge-platform", "url:cdn-cgi-challenge"),
                ("arkoselabs", "dom:arkose"),
                ("funcaptcha", "dom:funcaptcha"),
            ],
        )
        .or_else(|| {
            find_match(
                &[&title, &text],
                &[
                    ("verify you are human", "text:verify-human"),
                    ("i am not a robot", "text:not-a-robot"),
                    ("complete the security check", "text:security-check"),
                    ("solve the captcha", "text:captcha-prompt"),
                ],
            )
        }) {
            return Some(make(
                WallKind::Captcha,
                sig,
                "Human verification challenge detected; run paused in WAITING_HUMAN_WALL",
            ));
        }

        if input.has_otp_field {
            return Some(make(
                WallKind::TwoFactor,
                "dom:otp-field",
                "Two-factor verification required; run paused in WAITING_HUMAN_WALL",
            ));
        }
        if let Some(sig) = find_match(
            &[&html],
            &[
                (
                    "autocomplete=\"one-time-code\"",
                    "dom:autocomplete-one-time-code",
                ),
                (
                    "autocomplete='one-time-code'",
                    "dom:autocomplete-one-time-code",
                ),
            ],
        )
        .or_else(|| {
            find_match(
                &[&url],
                &[
                    ("/two-factor", "url:two-factor"),
                    ("/two_factor", "url:two_factor"),
                    ("/mfa", "url:mfa"),
                    ("/2fa", "url:2fa"),
                ],
            )
        })
        .or_else(|| {
            find_match(
                &[&title, &text],
                &[
                    ("two-factor authentication", "text:two-factor"),
                    ("2-step verification", "text:2-step"),
                    ("authenticator app", "text:authenticator-app"),
                    ("enter the 6-digit code", "text:6-digit-code"),
                    ("one-time verification code", "text:otp-prompt"),
                ],
            )
        }) {
            return Some(make(
                WallKind::TwoFactor,
                sig,
                "Two-factor verification required; run paused in WAITING_HUMAN_WALL",
            ));
        }

        if input.has_password_field {
            return Some(make(
                WallKind::SignIn,
                "dom:password-field",
                "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
            ));
        }
        if let Some(sig) = find_match(
            &[&html],
            &[
                ("type=\"password\"", "dom:input-password"),
                ("type='password'", "dom:input-password"),
            ],
        )
        .or_else(|| {
            find_match(
                &[&url],
                &[
                    ("/login", "url:login"),
                    ("/signin", "url:signin"),
                    ("/sign-in", "url:sign-in"),
                    ("/auth/login", "url:auth-login"),
                    ("accounts.google.com/v3/signin", "url:google-signin"),
                    ("login.microsoftonline.com", "url:microsoft-login"),
                ],
            )
        })
        .or_else(|| {
            find_match(
                &[&title, &text],
                &[
                    ("sign in to continue", "text:sign-in-to-continue"),
                    ("log in to continue", "text:log-in-to-continue"),
                    ("sign in to your account", "text:sign-in-account"),
                ],
            )
        }) {
            return Some(make(
                WallKind::SignIn,
                sig,
                "Sign-in gate detected; run paused in WAITING_HUMAN_WALL",
            ));
        }

        if let Some(sig) = find_match(
            &[&title, &text, &html],
            &[
                ("checking your browser", "text:checking-browser"),
                ("just a moment", "title:just-a-moment"),
                ("attention required!", "title:attention-required"),
                (
                    "enable javascript and cookies to continue",
                    "text:enable-js-cookies",
                ),
                ("ddos protection by", "text:ddos-protection"),
                (
                    "please wait while we verify your browser",
                    "text:verify-browser",
                ),
            ],
        )
        .or_else(|| find_match(&[&url], &[("/__cf_chl_", "url:cf-chl")]))
        {
            return Some(make(
                WallKind::Interstitial,
                sig,
                "Browser security interstitial detected; run paused in WAITING_HUMAN_WALL",
            ));
        }

        None
    }
}

fn find_match(haystacks: &[&str], needles: &[(&str, &'static str)]) -> Option<&'static str> {
    for (needle, signal) in needles {
        if haystacks.iter().any(|h| h.contains(needle)) {
            return Some(signal);
        }
    }
    None
}

pub fn extract_site_etld1(raw_url: &str) -> String {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return "unknown".to_string();
    };
    match parsed.host() {
        Some(Host::Domain(domain)) => {
            let trimmed = domain.trim_end_matches('.').to_ascii_lowercase();
            let labels: Vec<&str> = trimmed.split('.').filter(|s| !s.is_empty()).collect();
            if labels.len() >= 2 {
                format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1])
            } else {
                labels.first().copied().unwrap_or("unknown").to_string()
            }
        }
        Some(Host::Ipv4(ip)) => ip.to_string(),
        Some(Host::Ipv6(ip)) => format!("[{ip}]"),
        None => "unknown".to_string(),
    }
}

pub fn is_terminal_run_state(run_state: &str) -> bool {
    matches!(
        run_state.trim(),
        "DONE" | "ABORTED" | "CANCELLED" | "FAILED" | "ESTOPPED"
    )
}

pub fn guard_browser_interaction(
    run_state: &str,
    active_wall: Option<&WallDetection>,
    tool: BrowserTool,
) -> Result<(), WallGuardError> {
    if !tool.is_interact() {
        return Ok(());
    }
    let trimmed_state = run_state.trim();
    if trimmed_state == "WAITING_HUMAN_WALL" {
        let (kind, signal) = match active_wall {
            Some(wall) => (wall.kind.as_str().to_string(), wall.signal.clone()),
            None => (
                "human_wall".to_string(),
                "run_state:WAITING_HUMAN_WALL".to_string(),
            ),
        };
        return Err(WallGuardError::BlockedByHumanWall { kind, signal });
    }
    if let Some(wall) = active_wall {
        return Err(WallGuardError::BlockedByHumanWall {
            kind: wall.kind.as_str().to_string(),
            signal: wall.signal.clone(),
        });
    }
    if is_terminal_run_state(trimmed_state) {
        return Err(WallGuardError::RunAlreadyTerminal {
            state: trimmed_state.to_string(),
        });
    }
    if trimmed_state != "RUNNING" {
        return Err(WallGuardError::BlockedByHumanWall {
            kind: "non_running_state".to_string(),
            signal: format!("run_state:{trimmed_state}"),
        });
    }
    Ok(())
}

pub fn resolve_human_wall(
    run_state: &str,
    action: WallResolveAction,
) -> Result<WallResolution, WallGuardError> {
    let trimmed_state = run_state.trim();
    if trimmed_state != "WAITING_HUMAN_WALL" {
        return Err(WallGuardError::NotWaitingHumanWall {
            state: trimmed_state.to_string(),
        });
    }
    let terminal_state = match action {
        WallResolveAction::Finish => WallTerminalState::Done,
        WallResolveAction::Abort => WallTerminalState::Cancelled,
    };
    Ok(WallResolution {
        action,
        terminal_state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_kind_strings_and_etld1_match_contract() {
        assert_eq!(WallKind::Captcha.as_str(), "captcha");
        assert_eq!(WallKind::TwoFactor.as_str(), "two_factor");
        assert_eq!(WallKind::SignIn.as_str(), "sign_in");
        assert_eq!(WallKind::Interstitial.as_str(), "interstitial");
        assert_eq!(
            extract_site_etld1("https://sub.app.example.com/a"),
            "example.com"
        );
    }
}
