import Foundation

public enum KeyModifier: String, CaseIterable, Sendable, Hashable {
    case command
    case shift
    case option
    case control

    public static func parse(_ raw: String) -> KeyModifier? {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "cmd", "command", "meta", "super", "⌘":
            return .command
        case "shift", "⇧":
            return .shift
        case "opt", "option", "alt", "⌥":
            return .option
        case "ctrl", "control", "⌃":
            return .control
        default:
            return nil
        }
    }
}

public enum SafetyGuards {
    public static let redactedPlaceholder = "[redacted]"

    public static let blockedBundleIds: Set<String> = [
        "com.1password.1password",
        "com.agilebits.onepassword7",
        "com.bitwarden.desktop",
        "com.apple.passwords",
        "com.apple.keychainaccess",
        "com.dashlane.dashlane",
        "com.lastpass.lastpass",
        "org.keepassxc.keepassxc",
        "com.apple.systempreferences",
        "com.apple.systemsettings",
        "com.apple.terminal",
        "com.googlecode.iterm2",
        "com.apple.scripteditor2"
    ]

    private static let sensitiveSubstrings: [String] = [
        "password",
        "passcode",
        "passphrase",
        "secret",
        "token",
        "비밀번호",
        "암호",
        "보안코드"
    ]

    private static let sensitiveWordTokens: Set<String> = [
        "otp",
        "pin",
        "totp",
        "mfa",
        "2fa"
    ]

    private struct ShortcutSignature: Hashable {
        let key: String
        let modifiers: Set<KeyModifier>
    }

    private static let blockedShortcuts: Set<ShortcutSignature> = [
        ShortcutSignature(key: "q", modifiers: [.command]),
        ShortcutSignature(key: "q", modifiers: [.command, .shift]),
        ShortcutSignature(key: "escape", modifiers: [.command, .option]),
        ShortcutSignature(key: "q", modifiers: [.command, .control]),
        ShortcutSignature(key: "delete", modifiers: [.command]),
        ShortcutSignature(key: "delete", modifiers: [.command, .shift]),
        ShortcutSignature(key: "eject", modifiers: [.control]),
        ShortcutSignature(key: "power", modifiers: [.command, .option])
    ]

    public static func isBlockedApp(bundleId: String) -> Bool {
        let normalized = bundleId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return blockedBundleIds.contains(normalized)
    }

    public static func ensureAppAllowed(bundleId: String) throws {
        let trimmed = bundleId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw HelperError(code: .invalidParams, message: "bundleId is required")
        }
        if isBlockedApp(bundleId: trimmed) {
            throw HelperError(
                code: .blockedApp,
                message: "access to restricted app '\(trimmed)' is blocked"
            )
        }
    }

    public static func shouldRedact(
        role: String,
        subrole: String? = nil,
        title: String = "",
        description: String = "",
        identifier: String = "",
        placeholder: String = ""
    ) -> Bool {
        let normalizedRole = role.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let normalizedSubrole = (subrole ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if normalizedRole == "axsecuretextfield" || normalizedSubrole == "axsecuretextfield" {
            return true
        }
        let candidates = [role, subrole ?? "", title, description, identifier, placeholder]
        for candidate in candidates where matchesSensitivePattern(candidate) {
            return true
        }
        return false
    }

    public static func redactValueIfNeeded(
        value: String,
        role: String,
        subrole: String? = nil,
        title: String = "",
        description: String = "",
        identifier: String = "",
        placeholder: String = ""
    ) -> (value: String, redacted: Bool) {
        if shouldRedact(
            role: role,
            subrole: subrole,
            title: title,
            description: description,
            identifier: identifier,
            placeholder: placeholder
        ) {
            return (redactedPlaceholder, true)
        }
        return (value, false)
    }

    public static func normalizeKeyName(_ rawKey: String) -> String {
        switch rawKey.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "esc", "escape":
            return "escape"
        case "delete", "backspace", "del", "forwarddelete":
            return "delete"
        case "enter", "return":
            return "return"
        case "eject":
            return "eject"
        case "power", "shutdown":
            return "power"
        default:
            return rawKey.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
    }

    public static func isBlockedShortcut(
        key: String,
        modifiers: [String],
        allowSystemShortcut: Bool = false
    ) -> Bool {
        if allowSystemShortcut {
            return false
        }
        let normalizedKey = normalizeKeyName(key)
        var parsedModifiers: Set<KeyModifier> = []
        for rawModifier in modifiers {
            if let modifier = KeyModifier.parse(rawModifier) {
                parsedModifiers.insert(modifier)
            }
        }
        return blockedShortcuts.contains { blocked in
            blocked.key == normalizedKey && blocked.modifiers.isSubset(of: parsedModifiers)
        }
    }

    public static func ensureShortcutAllowed(
        key: String,
        modifiers: [String],
        allowSystemShortcut: Bool = false
    ) throws {
        if isBlockedShortcut(
            key: key,
            modifiers: modifiers,
            allowSystemShortcut: allowSystemShortcut
        ) {
            throw HelperError(
                code: .blockedShortcut,
                message: "system shortcut '\((modifiers + [key]).joined(separator: "+"))' is blocked"
            )
        }
    }

    private static func matchesSensitivePattern(_ text: String) -> Bool {
        guard !text.isEmpty else {
            return false
        }
        let lowered = text.lowercased()
        for substring in sensitiveSubstrings where lowered.contains(substring) {
            return true
        }
        let tokens = splitIdentifierTokens(text)
        for token in tokens where sensitiveWordTokens.contains(token) {
            return true
        }
        return false
    }

    private static func splitIdentifierTokens(_ text: String) -> [String] {
        var tokens: [String] = []
        var current = ""
        var previousWasLowerOrDigit = false

        for scalar in text.unicodeScalars {
            let isAlnum = CharacterSet.alphanumerics.contains(scalar)
            if !isAlnum {
                if !current.isEmpty {
                    tokens.append(current.lowercased())
                    current = ""
                }
                previousWasLowerOrDigit = false
                continue
            }
            let isUpper = CharacterSet.uppercaseLetters.contains(scalar)
            if isUpper && previousWasLowerOrDigit && !current.isEmpty {
                tokens.append(current.lowercased())
                current = ""
            }
            current.unicodeScalars.append(scalar)
            previousWasLowerOrDigit = !isUpper
        }
        if !current.isEmpty {
            tokens.append(current.lowercased())
        }
        return tokens
    }
}
