use serde_json::Value;

use crate::computer_use::protocol::extract_bundle_id;

pub const MAX_TEXT_INPUT_CHARS: usize = 4096;

pub const BLOCKED_BUNDLE_IDS: [&str; 13] = [
    "com.1password.1password",
    "com.agilebits.onepassword7",
    "com.bitwarden.desktop",
    "com.apple.Passwords",
    "com.apple.keychainaccess",
    "com.dashlane.Dashlane",
    "com.lastpass.LastPass",
    "org.keepassxc.keepassxc",
    "com.apple.systempreferences",
    "com.apple.SystemSettings",
    "com.apple.Terminal",
    "com.googlecode.iterm2",
    "com.apple.ScriptEditor2",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyViolation {
    pub code: &'static str,
    pub reason: String,
}

pub fn is_blocked_bundle_id(bundle_id: &str) -> bool {
    let trimmed = bundle_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    BLOCKED_BUNDLE_IDS
        .iter()
        .any(|blocked| blocked.eq_ignore_ascii_case(trimmed))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct NormalizedModifiers {
    cmd: bool,
    shift: bool,
    opt: bool,
    ctrl: bool,
}

fn parse_modifiers(modifiers: &[String]) -> NormalizedModifiers {
    let mut flags = NormalizedModifiers::default();
    for raw in modifiers {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" => flags.cmd = true,
            "shift" => flags.shift = true,
            "opt" | "option" | "alt" => flags.opt = true,
            "ctrl" | "control" => flags.ctrl = true,
            _ => {}
        }
    }
    flags
}

fn normalize_key(key: &str) -> String {
    let lower = key.trim().to_ascii_lowercase();
    match lower.as_str() {
        "escape" => "esc".to_string(),
        "backspace" | "del" | "forwarddelete" => "delete".to_string(),
        other => other.to_string(),
    }
}

pub fn is_dangerous_shortcut(key: &str, modifiers: &[String]) -> bool {
    let norm_key = normalize_key(key);
    let mods = parse_modifiers(modifiers);
    match norm_key.as_str() {
        "q" => mods.cmd,
        "esc" => mods.cmd && mods.opt,
        "delete" => mods.cmd,
        "eject" => mods.ctrl,
        "power" => mods.cmd && mods.opt,
        _ => false,
    }
}

pub fn validate_action_safety(method: &str, params: &Value) -> Result<(), SafetyViolation> {
    if let Some(bundle_id) = extract_bundle_id(params)
        && is_blocked_bundle_id(bundle_id)
    {
        return Err(SafetyViolation {
            code: "blocked_app",
            reason: format!("blocked_app:{bundle_id}"),
        });
    }

    if method == "press_key" {
        let key = params
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let modifiers: Vec<String> = params
            .get("modifiers")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let allow_system = params
            .get("allowSystemShortcut")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !allow_system && is_dangerous_shortcut(key, &modifiers) {
            return Err(SafetyViolation {
                code: "blocked_shortcut",
                reason: format!("blocked_shortcut:{key}"),
            });
        }
    }

    if method == "type_text"
        && let Some(text) = params.get("text").and_then(Value::as_str)
    {
        validate_text_payload("text", text)?;
    }

    if method == "set_value"
        && let Some(val) = params.get("value").and_then(Value::as_str)
    {
        validate_text_payload("value", val)?;
    }

    Ok(())
}

fn validate_text_payload(field: &str, text: &str) -> Result<(), SafetyViolation> {
    if text.contains('\0') {
        return Err(SafetyViolation {
            code: "invalid_text_payload",
            reason: format!("invalid_text_payload:{field}_contains_null"),
        });
    }
    if text.chars().count() > MAX_TEXT_INPUT_CHARS {
        return Err(SafetyViolation {
            code: "text_cap_exceeded",
            reason: format!("text_cap_exceeded:{field}_exceeds_{MAX_TEXT_INPUT_CHARS}"),
        });
    }
    Ok(())
}
