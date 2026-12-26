import SwiftUI
import XCTest
@testable import AgentFlowDesignSystem

final class SafeTextInputGuardTests: XCTestCase {
    func testAcceptsEditAndShouldClearFocusMatchLockState() {
        XCTAssertTrue(SafeTextInput.acceptsEdit(isLocked: false))
        XCTAssertFalse(SafeTextInput.acceptsEdit(isLocked: true))
        XCTAssertFalse(SafeTextInput.shouldClearFocus(isLocked: false))
        XCTAssertTrue(SafeTextInput.shouldClearFocus(isLocked: true))
    }

    func testShouldDisableControlWaitsUntilFocusIsCleared() {
        XCTAssertFalse(SafeTextInput.shouldDisableControl(isLocked: false, isFocused: false))
        XCTAssertFalse(SafeTextInput.shouldDisableControl(isLocked: false, isFocused: true))
        XCTAssertFalse(SafeTextInput.shouldDisableControl(isLocked: true, isFocused: true))
        XCTAssertTrue(SafeTextInput.shouldDisableControl(isLocked: true, isFocused: false))
    }

    func testResolvedFocusClearsOptionalAndBoolFocusWhenLocked() {
        XCTAssertEqual(SafeTextInput.resolvedFocus(current: Optional("body"), isLocked: false), "body")
        XCTAssertNil(SafeTextInput.resolvedFocus(current: Optional("body"), isLocked: true))
        XCTAssertTrue(SafeTextInput.resolvedFocus(current: true, isLocked: false))
        XCTAssertFalse(SafeTextInput.resolvedFocus(current: true, isLocked: true))
        XCTAssertFalse(SafeTextInput.resolvedFocus(current: false, isLocked: false))
    }

    @MainActor
    func testSourceBindingBlocksEditsWhenLockedAndForwardsWhenUnlocked() {
        var value = "initial"
        let source = Binding(get: { value }, set: { value = $0 })

        let locked = SafeTextInput.binding(source, isLocked: true)
        locked.wrappedValue = "blocked"
        XCTAssertEqual(value, "initial")
        XCTAssertEqual(locked.wrappedValue, "initial")

        let unlocked = SafeTextInput.binding(source, isLocked: false)
        unlocked.wrappedValue = "updated"
        XCTAssertEqual(value, "updated")
        XCTAssertEqual(unlocked.wrappedValue, "updated")
    }

    @MainActor
    func testGetSetBindingBlocksEditsWhenLockedAndForwardsWhenUnlocked() {
        var value = "draft"
        var writes: [String] = []

        let locked = SafeTextInput.binding(
            get: { value },
            set: {
                writes.append($0)
                value = $0
            },
            isLocked: true
        )
        locked.wrappedValue = "ignored"
        XCTAssertEqual(value, "draft")
        XCTAssertTrue(writes.isEmpty)

        let unlocked = SafeTextInput.binding(
            get: { value },
            set: {
                writes.append($0)
                value = $0
            },
            isLocked: false
        )
        unlocked.wrappedValue = "edited"
        XCTAssertEqual(value, "edited")
        XCTAssertEqual(writes, ["edited"])
    }
}
