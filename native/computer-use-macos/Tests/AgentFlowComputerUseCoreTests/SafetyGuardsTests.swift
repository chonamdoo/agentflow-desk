import Foundation
import XCTest
@testable import AgentFlowComputerUseCore

final class SafetyGuardsTests: XCTestCase {
    func testBlocksAllRequiredPasswordManagersAndHighRiskApps() {
        let blocked = [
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
            "com.apple.ScriptEditor2"
        ]

        for bundleId in blocked {
            XCTAssertTrue(SafetyGuards.isBlockedApp(bundleId: bundleId), bundleId)
            XCTAssertTrue(SafetyGuards.isBlockedApp(bundleId: bundleId.uppercased()), bundleId)
            XCTAssertThrowsError(try SafetyGuards.ensureAppAllowed(bundleId: bundleId)) { error in
                XCTAssertEqual((error as? HelperError)?.code, .blockedApp)
            }
        }
    }

    func testAllowsRegularAppsAndRejectsEmptyBundleId() throws {
        XCTAssertFalse(SafetyGuards.isBlockedApp(bundleId: "com.apple.TextEdit"))
        XCTAssertFalse(SafetyGuards.isBlockedApp(bundleId: "com.apple.finder"))
        XCTAssertNoThrow(try SafetyGuards.ensureAppAllowed(bundleId: "com.apple.TextEdit"))
        XCTAssertThrowsError(try SafetyGuards.ensureAppAllowed(bundleId: "   ")) { error in
            XCTAssertEqual((error as? HelperError)?.code, .invalidParams)
        }
    }

    func testRedactsSecureTextFieldAndSensitiveIndicators() {
        let secureField = SafetyGuards.redactValueIfNeeded(
            value: "hunter2",
            role: "AXSecureTextField"
        )
        XCTAssertEqual(secureField.value, "[redacted]")
        XCTAssertTrue(secureField.redacted)

        let secureSubrole = SafetyGuards.redactValueIfNeeded(
            value: "hunter2",
            role: "AXTextField",
            subrole: "AXSecureTextField"
        )
        XCTAssertEqual(secureSubrole.value, "[redacted]")
        XCTAssertTrue(secureSubrole.redacted)

        let sensitiveCases: [(title: String, desc: String, id: String, placeholder: String)] = [
            ("Password", "", "", ""),
            ("", "Enter your passcode", "", ""),
            ("", "", "api_secret_input", ""),
            ("One-Time OTP", "", "", ""),
            ("Enter PIN", "", "", ""),
            ("", "", "pinCodeField", ""),
            ("", "", "", "Paste access token"),
            ("비밀번호 입력", "", "", "")
        ]

        for item in sensitiveCases {
            let result = SafetyGuards.redactValueIfNeeded(
                value: "s3cr3t",
                role: "AXTextField",
                title: item.title,
                description: item.desc,
                identifier: item.id,
                placeholder: item.placeholder
            )
            XCTAssertEqual(result.value, "[redacted]")
            XCTAssertTrue(result.redacted)
        }
    }

    func testDoesNotOverRedactBenignLabels() {
        let benignCases: [(title: String, desc: String, id: String)] = [
            ("Search", "Find documents", "search_input"),
            ("Pinned items", "Show pinned messages", "pinnedToggle"),
            ("Spinning indicator", "Loading status", "spinnerView"),
            ("Hotspot settings", "Network preference", "hotspotToggle")
        ]

        for item in benignCases {
            let result = SafetyGuards.redactValueIfNeeded(
                value: "visible-text",
                role: "AXTextField",
                title: item.title,
                description: item.desc,
                identifier: item.id
            )
            XCTAssertEqual(result.value, "visible-text")
            XCTAssertFalse(result.redacted)
        }
    }

    func testBlocksDangerousShortcutsSupersetModifiersAndHonorsOverrideFlag() {
        let blockedShortcuts: [(String, [String])] = [
            ("q", ["cmd"]),
            ("Q", ["Command", "Shift"]),
            ("q", ["cmd", "opt", "shift"]),
            ("esc", ["cmd", "option"]),
            ("escape", ["meta", "alt"]),
            ("escape", ["cmd", "opt", "shift"]),
            ("q", ["cmd", "ctrl"]),
            ("delete", ["cmd"]),
            ("backspace", ["cmd", "shift"]),
            ("delete", ["cmd", "opt", "ctrl"]),
            ("eject", ["ctrl"]),
            ("eject", ["ctrl", "shift"]),
            ("power", ["cmd", "option"]),
            ("power", ["cmd", "opt", "shift"])
        ]

        for (key, modifiers) in blockedShortcuts {
            XCTAssertTrue(
                SafetyGuards.isBlockedShortcut(key: key, modifiers: modifiers),
                "\(modifiers)+\(key)"
            )
            XCTAssertThrowsError(
                try SafetyGuards.ensureShortcutAllowed(key: key, modifiers: modifiers)
            ) { error in
                XCTAssertEqual((error as? HelperError)?.code, .blockedShortcut)
            }
            XCTAssertFalse(
                SafetyGuards.isBlockedShortcut(
                    key: key,
                    modifiers: modifiers,
                    allowSystemShortcut: true
                )
            )
            XCTAssertNoThrow(
                try SafetyGuards.ensureShortcutAllowed(
                    key: key,
                    modifiers: modifiers,
                    allowSystemShortcut: true
                )
            )
        }

        XCTAssertFalse(SafetyGuards.isBlockedShortcut(key: "q", modifiers: ["shift"]))
        XCTAssertFalse(SafetyGuards.isBlockedShortcut(key: "escape", modifiers: ["option"]))
        XCTAssertFalse(SafetyGuards.isBlockedShortcut(key: "c", modifiers: ["cmd"]))
        XCTAssertFalse(SafetyGuards.isBlockedShortcut(key: "v", modifiers: ["cmd"]))
        XCTAssertFalse(SafetyGuards.isBlockedShortcut(key: "return", modifiers: []))
    }

    func testSessionLockDictionaryParsingFailsClosedOnNil() {
        XCTAssertTrue(
            SessionLockProbe.isSessionLocked(dictionary: [SessionLockProbe.screenLockedKey: true])
        )
        XCTAssertTrue(
            SessionLockProbe.isSessionLocked(
                dictionary: [SessionLockProbe.screenLockedKey: NSNumber(value: 1)]
            )
        )
        XCTAssertTrue(SessionLockProbe.isSessionLocked(dictionary: nil))
        XCTAssertFalse(
            SessionLockProbe.isSessionLocked(dictionary: [SessionLockProbe.screenLockedKey: false])
        )
        XCTAssertFalse(SessionLockProbe.isSessionLocked(dictionary: [:]))
    }

    func testPostActionVerifierDetectsDelayedChangeSecureCharCountAndTimeout() {
        let baseline = VerificationSnapshot(
            windowTitle: "Untitled",
            focusedRole: "AXTextField",
            focusedTitle: "Name",
            focusedValue: "old",
            targetValue: "old",
            targetFocused: true
        )

        var pollCount = 0
        let changed = PostActionVerifier.waitForChange(
            baseline: baseline,
            expectedTargetValue: "new",
            timeout: 0.2,
            pollInterval: 0.02
        ) {
            pollCount += 1
            if pollCount >= 2 {
                return VerificationSnapshot(
                    windowTitle: "Untitled",
                    focusedRole: "AXTextField",
                    focusedTitle: "Name",
                    focusedValue: "new",
                    targetValue: "new",
                    targetFocused: true
                )
            }
            return baseline
        }
        XCTAssertTrue(changed)
        XCTAssertGreaterThanOrEqual(pollCount, 2)

        let unchanged = PostActionVerifier.waitForChange(
            baseline: baseline,
            timeout: 0.05,
            pollInterval: 0.01
        ) {
            baseline
        }
        XCTAssertFalse(unchanged)

        let secureBaseline = VerificationSnapshot(
            windowTitle: "Login",
            focusedRole: "AXSecureTextField",
            focusedTitle: "Password",
            focusedValue: "[redacted]",
            focusedCharCount: 0,
            targetValue: "[redacted]",
            targetCharCount: 0,
            targetFocused: true
        )
        var securePoll = 0
        let secureVerified = PostActionVerifier.waitForChange(
            baseline: secureBaseline,
            expectedTargetCharCount: 12,
            timeout: 0.2,
            pollInterval: 0.02
        ) {
            securePoll += 1
            return VerificationSnapshot(
                windowTitle: "Login",
                focusedRole: "AXSecureTextField",
                focusedTitle: "Password",
                focusedValue: "[redacted]",
                focusedCharCount: securePoll >= 2 ? 12 : 0,
                targetValue: "[redacted]",
                targetCharCount: securePoll >= 2 ? 12 : 0,
                targetFocused: true
            )
        }
        XCTAssertTrue(secureVerified)

        let secureMissingCount = PostActionVerifier.waitForChange(
            baseline: secureBaseline,
            expectedTargetCharCount: 12,
            timeout: 0.04,
            pollInterval: 0.01
        ) {
            VerificationSnapshot(
                windowTitle: "Login",
                focusedRole: "AXSecureTextField",
                focusedTitle: "Password",
                focusedValue: "[redacted]",
                targetValue: "[redacted]",
                targetCharCount: nil,
                targetFocused: true
            )
        }
        XCTAssertFalse(secureMissingCount)
    }

    func testWaitUntilFrontmostPollsAndTimesOut() {
        var attempts = 0
        let becameFrontmost = AccessibilityDriver.waitUntilFrontmost(
            targetPid: 4242,
            timeout: 0.2,
            pollInterval: 0.01
        ) {
            attempts += 1
            return attempts >= 3 ? 4242 : 1000
        }
        XCTAssertTrue(becameFrontmost)
        XCTAssertGreaterThanOrEqual(attempts, 3)

        let timedOut = AccessibilityDriver.waitUntilFrontmost(
            targetPid: 4242,
            timeout: 0.04,
            pollInterval: 0.01
        ) {
            1000
        }
        XCTAssertFalse(timedOut)
    }

    func testPostActionVerifierRejectsUnchangedCharCountBaselineAndUsesUTF16Length() {
        let unchangedBaseline = VerificationSnapshot(
            windowTitle: "Login",
            focusedRole: "AXSecureTextField",
            focusedTitle: "Password",
            focusedValue: "[redacted]",
            focusedCharCount: 8,
            targetValue: "[redacted]",
            targetCharCount: 8,
            targetFocused: true
        )
        let falselyVerified = PostActionVerifier.waitForChange(
            baseline: unchangedBaseline,
            expectedTargetCharCount: 8,
            timeout: 0.04,
            pollInterval: 0.01
        ) {
            unchangedBaseline
        }
        XCTAssertFalse(falselyVerified)

        let surrogateValue = "🔐abc"
        XCTAssertEqual(surrogateValue.count, 4)
        XCTAssertEqual(surrogateValue.utf16.count, 5)

        let emptyBaseline = VerificationSnapshot(
            windowTitle: "Login",
            focusedRole: "AXSecureTextField",
            focusedTitle: "Password",
            focusedValue: "[redacted]",
            focusedCharCount: 0,
            targetValue: "[redacted]",
            targetCharCount: 0,
            targetFocused: true
        )
        let wrongGraphemeCount = PostActionVerifier.waitForChange(
            baseline: emptyBaseline,
            expectedTargetCharCount: surrogateValue.utf16.count,
            timeout: 0.04,
            pollInterval: 0.01
        ) {
            VerificationSnapshot(
                windowTitle: "Login",
                focusedRole: "AXSecureTextField",
                focusedTitle: "Password",
                focusedValue: "[redacted]",
                focusedCharCount: 4,
                targetValue: "[redacted]",
                targetCharCount: 4,
                targetFocused: true
            )
        }
        XCTAssertFalse(wrongGraphemeCount)

        let utf16Matched = PostActionVerifier.waitForChange(
            baseline: emptyBaseline,
            expectedTargetCharCount: surrogateValue.utf16.count,
            timeout: 0.05,
            pollInterval: 0.01
        ) {
            VerificationSnapshot(
                windowTitle: "Login",
                focusedRole: "AXSecureTextField",
                focusedTitle: "Password",
                focusedValue: "[redacted]",
                focusedCharCount: 5,
                targetValue: "[redacted]",
                targetCharCount: 5,
                targetFocused: true
            )
        }
        XCTAssertTrue(utf16Matched)
    }
}
