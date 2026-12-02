import ApplicationServices
import CoreGraphics
import Foundation
import XCTest
@testable import AgentFlowComputerUseCore

private final class RecordingHIDEventPoster: HIDEventPosting, @unchecked Sendable {
    enum Event: Equatable {
        case mouseMove(CGPoint, MouseButtonKind)
        case mouseClick(CGPoint, MouseButtonKind, Int64)
        case unicodeChunk(String)
        case keyCode(CGKeyCode, UInt64)
        case scroll(CGPoint, Double, Double)
    }

    private let lock = NSLock()
    private var recordedEvents: [Event] = []

    var events: [Event] {
        lock.withLock { recordedEvents }
    }

    var unicodeChunks: [String] {
        events.compactMap { event in
            if case .unicodeChunk(let text) = event {
                return text
            }
            return nil
        }
    }

    var mouseClicks: [Int64] {
        events.compactMap { event in
            if case .mouseClick(_, _, let clickState) = event {
                return clickState
            }
            return nil
        }
    }

    func postMouseMove(to point: CGPoint, button: MouseButtonKind) throws {
        lock.withLock {
            recordedEvents.append(.mouseMove(point, button))
        }
    }

    func postMouseClick(at point: CGPoint, button: MouseButtonKind, clickState: Int64) throws {
        lock.withLock {
            recordedEvents.append(.mouseClick(point, button, clickState))
        }
    }

    func postUnicodeChunk(_ chunk: [UniChar]) throws {
        let text = String(utf16CodeUnits: chunk, count: chunk.count)
        lock.withLock {
            recordedEvents.append(.unicodeChunk(text))
        }
    }

    func postKeyCode(_ virtualKey: CGKeyCode, flags: CGEventFlags) throws {
        lock.withLock {
            recordedEvents.append(.keyCode(virtualKey, flags.rawValue))
        }
    }

    func postScroll(at point: CGPoint, deltaX: Double, deltaY: Double) throws {
        lock.withLock {
            recordedEvents.append(.scroll(point, deltaX, deltaY))
        }
    }
}

private final class SequenceProvider<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private let values: [Value]
    private var index = 0

    init(_ values: [Value]) {
        self.values = values
    }

    func next() -> Value {
        lock.withLock {
            let current = values[min(index, values.count - 1)]
            if index < values.count - 1 {
                index += 1
            }
            return current
        }
    }
}

final class FocusAndWindowPinningTests: XCTestCase {
    func testClickAbortsWithOutOfScopeWhenFrontmostPidDriftsToBlockedAppAfterActivation() async {
        let targetPid: pid_t = 4242
        let blockedPid: pid_t = 9001
        let pidSequence = SequenceProvider<pid_t?>([targetPid, blockedPid])
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { pidSequence.next() },
            hitTestPidProvider: { _ in targetPid },
            windowBoundsProvider: { _ in [CGRect(x: 0, y: 0, width: 800, height: 600)] },
            bundleIdForPidProvider: { pid in
                pid == blockedPid ? "com.apple.Passwords" : "com.apple.TextEdit"
            }
        )
        let dispatcher = RPCDispatcher(driver: driver, eventPoster: poster)

        let response = await dispatcher.dispatch(
            RPCRequest(
                id: "drift-click-1",
                method: "click",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "x": .double(120),
                    "y": .double(120)
                ])
            )
        )

        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .outOfScope)
        XCTAssertTrue(poster.events.isEmpty)
    }

    func testDoubleClickAbortsSecondClickWhenFocusDriftsDuringSleep() async {
        let targetPid: pid_t = 4242
        let blockedPid: pid_t = 9002
        let pidSequence = SequenceProvider<pid_t?>([targetPid, targetPid, blockedPid])
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { pidSequence.next() },
            hitTestPidProvider: { _ in targetPid },
            windowBoundsProvider: { _ in [CGRect(x: 0, y: 0, width: 800, height: 600)] },
            bundleIdForPidProvider: { pid in
                pid == blockedPid ? "com.apple.Terminal" : "com.apple.TextEdit"
            }
        )
        let dispatcher = RPCDispatcher(
            driver: driver,
            eventPoster: poster,
            doubleClickInterval: 0.03
        )

        let response = await dispatcher.dispatch(
            RPCRequest(
                id: "drift-double-click-1",
                method: "click",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "x": .double(120),
                    "y": .double(120),
                    "doubleClick": .bool(true)
                ])
            )
        )

        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .outOfScope)
        XCTAssertEqual(poster.mouseClicks, [1])
    }

    func testTypeTextAbortsBeforeFirstChunkWhenFrontmostPidDriftsAfterActivation() async {
        let targetPid: pid_t = 4242
        let blockedPid: pid_t = 9003
        let pidSequence = SequenceProvider<pid_t?>([targetPid, blockedPid])
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { pidSequence.next() },
            bundleIdForPidProvider: { pid in
                pid == blockedPid ? "com.1password.1password" : "com.apple.TextEdit"
            }
        )
        let dispatcher = RPCDispatcher(driver: driver, eventPoster: poster)

        let response = await dispatcher.dispatch(
            RPCRequest(
                id: "drift-type-1",
                method: "type_text",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "text": .string("hello world")
                ])
            )
        )

        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .outOfScope)
        XCTAssertTrue(poster.events.isEmpty)
    }

    func testTypeTextAbortsMidChunkWhenFrontmostPidDriftsBetween16UTF16Chunks() async {
        let targetPid: pid_t = 4242
        let blockedPid: pid_t = 9004
        let pidSequence = SequenceProvider<pid_t?>([targetPid, targetPid, blockedPid])
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { pidSequence.next() },
            bundleIdForPidProvider: { pid in
                pid == blockedPid ? "com.apple.Passwords" : "com.apple.TextEdit"
            }
        )
        let dispatcher = RPCDispatcher(driver: driver, eventPoster: poster)

        let payload = "0123456789abcdefABCDEFGHIJKLMNOPtail"
        let response = await dispatcher.dispatch(
            RPCRequest(
                id: "drift-type-chunk-1",
                method: "type_text",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "text": .string(payload)
                ])
            )
        )

        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .outOfScope)
        XCTAssertEqual(poster.unicodeChunks, ["0123456789abcdef"])
    }

    func testTypeTextAbortsMidChunkWhenPinnedWindowDriftsWithinSamePid() async {
        let targetPid: pid_t = 4242
        let pinnedWindow: CGWindowID = 101
        let sheetWindow: CGWindowID = 202
        let windowSequence = SequenceProvider<CGWindowID?>([pinnedWindow, sheetWindow])
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { targetPid }
        )
        let dispatcher = RPCDispatcher(
            driver: driver,
            eventPoster: poster,
            frontmostWindowProvider: { windowSequence.next() }
        )

        let payload = "0123456789abcdefSECONDCHUNK12345"
        let response = await dispatcher.dispatch(
            RPCRequest(
                id: "drift-type-window-1",
                method: "type_text",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "windowId": .int(Int(pinnedWindow)),
                    "text": .string(payload)
                ])
            )
        )

        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .outOfScope)
        XCTAssertEqual(poster.unicodeChunks, ["0123456789abcdef"])
    }

    func testPressKeyAbortsWithOutOfScopeWhenFrontmostPidDriftsAfterActivation() async {
        let targetPid: pid_t = 4242
        let otherPid: pid_t = 7777
        let pidSequence = SequenceProvider<pid_t?>([targetPid, otherPid])
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { pidSequence.next() }
        )
        let dispatcher = RPCDispatcher(driver: driver, eventPoster: poster)

        let response = await dispatcher.dispatch(
            RPCRequest(
                id: "drift-key-1",
                method: "press_key",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "key": .string("return")
                ])
            )
        )

        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .outOfScope)
        XCTAssertTrue(poster.events.isEmpty)
    }

    func testVerifyCoordinateScopeRejectsPinnedCGWindowIdMismatchOnSamePid() throws {
        let targetPid: pid_t = 4242
        let pinnedWindowId: CGWindowID = 101
        let overlappingSheetId: CGWindowID = 202

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            hitTestPidProvider: { _ in targetPid },
            windowEntriesProvider: {
                [
                    WindowBoundsEntry(
                        windowId: overlappingSheetId,
                        ownerPid: targetPid,
                        bounds: CGRect(x: 0, y: 0, width: 400, height: 300),
                        title: "Sheet"
                    ),
                    WindowBoundsEntry(
                        windowId: pinnedWindowId,
                        ownerPid: targetPid,
                        bounds: CGRect(x: 0, y: 0, width: 800, height: 600),
                        title: "Document"
                    )
                ]
            }
        )

        XCTAssertThrowsError(
            try driver.verifyCoordinateScope(
                bundleId: "com.apple.TextEdit",
                point: CGPoint(x: 150, y: 150),
                windowId: pinnedWindowId
            )
        ) { error in
            XCTAssertEqual((error as? HelperError)?.code, .outOfScope)
        }

        XCTAssertNoThrow(
            try driver.verifyCoordinateScope(
                bundleId: "com.apple.TextEdit",
                point: CGPoint(x: 650, y: 500),
                windowId: pinnedWindowId
            )
        )
    }

    func testVerifyCoordinateScopeRejectsHitWindowIdProviderMismatch() {
        let targetPid: pid_t = 4242
        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            hitTestPidProvider: { _ in targetPid },
            windowBoundsProvider: { _ in [CGRect(x: 0, y: 0, width: 800, height: 600)] },
            hitWindowIdProvider: { _ in 202 }
        )

        XCTAssertThrowsError(
            try driver.verifyCoordinateScope(
                bundleId: "com.apple.TextEdit",
                point: CGPoint(x: 100, y: 100),
                windowId: 101
            )
        ) { error in
            XCTAssertEqual((error as? HelperError)?.code, .outOfScope)
        }
    }

    func testPinnedWindowFromCapturedRefRejectsSamePidSheetDriftInDispatcher() async {
        let targetPid: pid_t = 4242
        let bundleId = "com.apple.TextEdit"
        let pinnedWindowId: CGWindowID = 101
        let sheetWindowId: CGWindowID = 202
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { id in
                AppHandle(bundleId: id, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { targetPid },
            hitTestPidProvider: { _ in targetPid },
            elementCenterProvider: { _ in CGPoint(x: 120, y: 120) },
            pressElementProvider: { _ in false },
            windowEntriesProvider: {
                [
                    WindowBoundsEntry(
                        windowId: sheetWindowId,
                        ownerPid: targetPid,
                        bounds: CGRect(x: 0, y: 0, width: 400, height: 300),
                        title: "Sheet"
                    ),
                    WindowBoundsEntry(
                        windowId: pinnedWindowId,
                        ownerPid: targetPid,
                        bounds: CGRect(x: 0, y: 0, width: 800, height: 600),
                        title: "Document"
                    )
                ]
            }
        )
        let dummyElement = AXUIElementCreateApplication(getpid())
        driver.storeElementRefs(["n1": dummyElement], for: bundleId, windowId: pinnedWindowId)
        let dispatcher = RPCDispatcher(driver: driver, eventPoster: poster)

        let driftedClick = await dispatcher.dispatch(
            RPCRequest(
                id: "pin-ref-1",
                method: "click",
                params: .object([
                    "bundleId": .string(bundleId),
                    "refId": .string("n1")
                ])
            )
        )

        XCTAssertFalse(driftedClick.ok)
        XCTAssertEqual(driftedClick.error?.code, .outOfScope)
        XCTAssertTrue(poster.events.isEmpty)

        let mismatchedExplicitWindow = await dispatcher.dispatch(
            RPCRequest(
                id: "pin-ref-2",
                method: "click",
                params: .object([
                    "bundleId": .string(bundleId),
                    "refId": .string("n1"),
                    "windowId": .int(Int(sheetWindowId))
                ])
            )
        )

        XCTAssertFalse(mismatchedExplicitWindow.ok)
        XCTAssertEqual(mismatchedExplicitWindow.error?.code, .outOfScope)
        XCTAssertTrue(poster.events.isEmpty)
    }

    func testWindowCaptureSelectionPinsCGWindowIdAndFailsClosedOnMismatch() {
        let targetPid: pid_t = 4242
        let sheet = WindowCaptureCandidate(
            windowId: 202,
            ownerPid: targetPid,
            windowLayer: 0,
            frame: CGRect(x: 50, y: 50, width: 400, height: 300),
            title: "Save Sheet"
        )
        let document = WindowCaptureCandidate(
            windowId: 101,
            ownerPid: targetPid,
            windowLayer: 0,
            frame: CGRect(x: 0, y: 0, width: 800, height: 600),
            title: "Document"
        )

        let matched = WindowCapture.selectWindowCandidate(
            from: [sheet, document],
            pid: targetPid,
            windowId: 101,
            windowTitle: "Save Sheet"
        )
        XCTAssertEqual(matched, document)

        let missingPinned = WindowCapture.selectWindowCandidate(
            from: [sheet],
            pid: targetPid,
            windowId: 101,
            windowTitle: "Save Sheet"
        )
        XCTAssertNil(missingPinned)

        let fallbackTitle = WindowCapture.selectWindowCandidate(
            from: [sheet, document],
            pid: targetPid,
            windowId: nil,
            windowTitle: "Document"
        )
        XCTAssertEqual(fallbackTitle, document)
    }

    func testInputDriverTypeTextChecksFocusBeforeNewlineAndTabControlKeys() {
        let targetPid: pid_t = 4242
        let otherPid: pid_t = 8888
        let pidSequence = SequenceProvider<pid_t?>([targetPid, otherPid])
        let poster = RecordingHIDEventPoster()
        let focusGuard = InputFocusGuard(
            targetBundleId: "com.apple.TextEdit",
            targetPid: targetPid,
            frontmostPidProvider: { pidSequence.next() }
        )

        XCTAssertThrowsError(
            try InputDriver.typeText(
                "abc\ndef",
                eventPoster: poster,
                focusGuard: focusGuard
            )
        ) { error in
            XCTAssertEqual((error as? HelperError)?.code, .outOfScope)
        }

        XCTAssertEqual(poster.events, [.unicodeChunk("abc")])
    }

    func testScrollAbortsWithOutOfScopeWhenFrontmostPidDriftsAfterActivation() async {
        let targetPid: pid_t = 4242
        let blockedPid: pid_t = 9005
        let pidSequence = SequenceProvider<pid_t?>([targetPid, blockedPid])
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { pidSequence.next() },
            hitTestPidProvider: { _ in targetPid },
            windowBoundsProvider: { _ in [CGRect(x: 0, y: 0, width: 800, height: 600)] },
            bundleIdForPidProvider: { pid in
                pid == blockedPid ? "com.apple.Passwords" : "com.apple.TextEdit"
            }
        )
        let dispatcher = RPCDispatcher(driver: driver, eventPoster: poster)

        let response = await dispatcher.dispatch(
            RPCRequest(
                id: "drift-scroll-1",
                method: "scroll",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "x": .double(100),
                    "y": .double(100),
                    "deltaX": .double(0),
                    "deltaY": .double(-40)
                ])
            )
        )

        XCTAssertFalse(response.ok)
        XCTAssertEqual(response.error?.code, .outOfScope)
        XCTAssertTrue(poster.events.isEmpty)
    }

    func testPinnedFocusAllowsMatchingClickTypeTextAndPressKeyAndRejectsInvalidWindowId() async {
        let targetPid: pid_t = 4242
        let pinnedWindowId: CGWindowID = 101
        let poster = RecordingHIDEventPoster()

        let driver = AccessibilityDriver(
            isTrustedProvider: { true },
            isSessionLockedProvider: { false },
            runningAppProvider: { bundleId in
                AppHandle(bundleId: bundleId, processIdentifier: targetPid)
            },
            activateAppProvider: { _ in true },
            frontmostPidProvider: { targetPid },
            hitTestPidProvider: { _ in targetPid },
            frontmostWindowProvider: { pinnedWindowId },
            bundleIdForPidProvider: { _ in "com.apple.TextEdit" },
            windowEntriesProvider: {
                [
                    WindowBoundsEntry(
                        windowId: pinnedWindowId,
                        ownerPid: targetPid,
                        bounds: CGRect(x: 0, y: 0, width: 800, height: 600),
                        title: "Document"
                    )
                ]
            }
        )
        let dispatcher = RPCDispatcher(
            driver: driver,
            eventPoster: poster,
            doubleClickInterval: 0.005
        )

        let invalidWindowResp = await dispatcher.dispatch(
            RPCRequest(
                id: "win-invalid",
                method: "click",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "x": .double(100),
                    "y": .double(100),
                    "windowId": .int(0)
                ])
            )
        )
        XCTAssertFalse(invalidWindowResp.ok)
        XCTAssertEqual(invalidWindowResp.error?.code, .invalidParams)

        let validClick = await dispatcher.dispatch(
            RPCRequest(
                id: "win-valid-click",
                method: "click",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "x": .double(100),
                    "y": .double(100),
                    "doubleClick": .bool(true),
                    "windowId": .int(Int(pinnedWindowId))
                ])
            )
        )
        XCTAssertTrue(validClick.ok)
        XCTAssertEqual(poster.mouseClicks, [1, 2])

        let validType = await dispatcher.dispatch(
            RPCRequest(
                id: "win-valid-type",
                method: "type_text",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "text": .string("0123456789abcdefXY"),
                    "windowId": .int(Int(pinnedWindowId))
                ])
            )
        )
        XCTAssertTrue(validType.ok)
        XCTAssertEqual(poster.unicodeChunks, ["0123456789abcdef", "XY"])

        let validKey = await dispatcher.dispatch(
            RPCRequest(
                id: "win-valid-key",
                method: "press_key",
                params: .object([
                    "bundleId": .string("com.apple.TextEdit"),
                    "key": .string("return"),
                    "windowId": .int(Int(pinnedWindowId))
                ])
            )
        )
        XCTAssertTrue(validKey.ok)
    }
}
