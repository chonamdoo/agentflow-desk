import CoreGraphics
import Foundation

public enum MouseButtonKind: String, Sendable, Equatable {
    case left
    case right

    public static func parse(_ raw: String?) throws -> MouseButtonKind {
        guard let raw else {
            return .left
        }
        guard let button = MouseButtonKind(rawValue: raw.lowercased()) else {
            throw HelperError(
                code: .invalidParams,
                message: "invalid mouse button '\(raw)'"
            )
        }
        return button
    }
}

public protocol HIDEventPosting: Sendable {
    func postMouseMove(to point: CGPoint, button: MouseButtonKind) throws
    func postMouseClick(at point: CGPoint, button: MouseButtonKind, clickState: Int64) throws
    func postUnicodeChunk(_ chunk: [UniChar]) throws
    func postKeyCode(_ virtualKey: CGKeyCode, flags: CGEventFlags) throws
    func postScroll(at point: CGPoint, deltaX: Double, deltaY: Double) throws
}

public struct CGHIDEventPoster: HIDEventPosting {
    public static let shared = CGHIDEventPoster()

    public init() {}

    public func postMouseMove(to point: CGPoint, button: MouseButtonKind) throws {
        guard let source = CGEventSource(stateID: .hidSystemState) else {
            throw HelperError(code: .internalError, message: "failed to create CGEventSource")
        }
        let cgButton: CGMouseButton = button == .left ? .left : .right
        if let moveEvent = CGEvent(
            mouseEventSource: source,
            mouseType: .mouseMoved,
            mouseCursorPosition: point,
            mouseButton: cgButton
        ) {
            moveEvent.post(tap: .cghidEventTap)
        }
    }

    public func postMouseClick(at point: CGPoint, button: MouseButtonKind, clickState: Int64) throws {
        guard let source = CGEventSource(stateID: .hidSystemState) else {
            throw HelperError(code: .internalError, message: "failed to create CGEventSource")
        }
        let cgButton: CGMouseButton = button == .left ? .left : .right
        let downType: CGEventType = button == .left ? .leftMouseDown : .rightMouseDown
        let upType: CGEventType = button == .left ? .leftMouseUp : .rightMouseUp
        guard let down = CGEvent(
            mouseEventSource: source,
            mouseType: downType,
            mouseCursorPosition: point,
            mouseButton: cgButton
        ), let up = CGEvent(
            mouseEventSource: source,
            mouseType: upType,
            mouseCursorPosition: point,
            mouseButton: cgButton
        ) else {
            throw HelperError(code: .internalError, message: "failed to create mouse CGEvent")
        }
        down.setIntegerValueField(.mouseEventClickState, value: clickState)
        up.setIntegerValueField(.mouseEventClickState, value: clickState)
        down.post(tap: .cghidEventTap)
        up.post(tap: .cghidEventTap)
    }

    public func postUnicodeChunk(_ chunk: [UniChar]) throws {
        guard let source = CGEventSource(stateID: .hidSystemState) else {
            throw HelperError(code: .internalError, message: "failed to create CGEventSource")
        }
        var mutableChunk = chunk
        guard let keyDown = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: true),
              let keyUp = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: false) else {
            throw HelperError(code: .internalError, message: "failed to create unicode CGEvent")
        }
        keyDown.keyboardSetUnicodeString(stringLength: mutableChunk.count, unicodeString: &mutableChunk)
        keyUp.keyboardSetUnicodeString(stringLength: mutableChunk.count, unicodeString: &mutableChunk)
        keyDown.post(tap: .cghidEventTap)
        keyUp.post(tap: .cghidEventTap)
    }

    public func postKeyCode(_ virtualKey: CGKeyCode, flags: CGEventFlags) throws {
        guard let source = CGEventSource(stateID: .hidSystemState) else {
            throw HelperError(code: .internalError, message: "failed to create CGEventSource")
        }
        guard let keyDown = CGEvent(keyboardEventSource: source, virtualKey: virtualKey, keyDown: true),
              let keyUp = CGEvent(keyboardEventSource: source, virtualKey: virtualKey, keyDown: false) else {
            throw HelperError(code: .internalError, message: "failed to create keyboard CGEvent")
        }
        keyDown.flags = flags
        keyUp.flags = flags
        keyDown.post(tap: .cghidEventTap)
        keyUp.post(tap: .cghidEventTap)
    }

    public func postScroll(at point: CGPoint, deltaX: Double, deltaY: Double) throws {
        guard let source = CGEventSource(stateID: .hidSystemState) else {
            throw HelperError(code: .internalError, message: "failed to create CGEventSource")
        }
        if let moveEvent = CGEvent(
            mouseEventSource: source,
            mouseType: .mouseMoved,
            mouseCursorPosition: point,
            mouseButton: .left
        ) {
            moveEvent.post(tap: .cghidEventTap)
        }
        let wheelY = Int32(clamping: Int(deltaY.rounded()))
        let wheelX = Int32(clamping: Int(deltaX.rounded()))
        guard let scrollEvent = CGEvent(
            scrollWheelEvent2Source: source,
            units: .pixel,
            wheelCount: 2,
            wheel1: wheelY,
            wheel2: wheelX,
            wheel3: 0
        ) else {
            throw HelperError(code: .internalError, message: "failed to create scroll CGEvent")
        }
        scrollEvent.post(tap: .cghidEventTap)
    }
}

public struct InputFocusGuard: Sendable {
    public let targetBundleId: String
    public let targetPid: pid_t
    public let pinnedWindowId: CGWindowID?
    public let frontmostPidProvider: @Sendable () -> pid_t?
    public let frontmostWindowProvider: @Sendable () -> CGWindowID?
    public let bundleIdForPidProvider: @Sendable (pid_t) -> String?
    public let coordinateScopeVerifier: (@Sendable (CGPoint) throws -> Void)?

    public init(
        targetBundleId: String,
        targetPid: pid_t,
        pinnedWindowId: CGWindowID? = nil,
        frontmostPidProvider: @escaping @Sendable () -> pid_t?,
        frontmostWindowProvider: @escaping @Sendable () -> CGWindowID? = { nil },
        bundleIdForPidProvider: @escaping @Sendable (pid_t) -> String? = { _ in nil },
        coordinateScopeVerifier: (@Sendable (CGPoint) throws -> Void)? = nil
    ) {
        self.targetBundleId = targetBundleId
        self.targetPid = targetPid
        self.pinnedWindowId = pinnedWindowId
        self.frontmostPidProvider = frontmostPidProvider
        self.frontmostWindowProvider = frontmostWindowProvider
        self.bundleIdForPidProvider = bundleIdForPidProvider
        self.coordinateScopeVerifier = coordinateScopeVerifier
    }

    public func verify(at point: CGPoint? = nil) throws {
        guard let activePid = frontmostPidProvider() else {
            throw HelperError(
                code: .outOfScope,
                message: "no frontmost application active for '\(targetBundleId)'"
            )
        }
        if let activeBundleId = bundleIdForPidProvider(activePid),
           SafetyGuards.isBlockedApp(bundleId: activeBundleId) {
            throw HelperError(
                code: .outOfScope,
                message: "frontmost application drifted to blocked app '\(activeBundleId)'"
            )
        }
        guard activePid == targetPid else {
            throw HelperError(
                code: .outOfScope,
                message: "frontmost application drifted away from '\(targetBundleId)'"
            )
        }
        if let pinnedWindowId {
            guard let activeWindowId = frontmostWindowProvider(),
                  activeWindowId == pinnedWindowId else {
                throw HelperError(
                    code: .outOfScope,
                    message: "frontmost window drifted from pinned windowId \(pinnedWindowId)"
                )
            }
        }
        if let point, let coordinateScopeVerifier {
            try coordinateScopeVerifier(point)
        }
    }
}

public enum InputDriver {
    public static let defaultDoubleClickInterval: TimeInterval = 0.03
    public static let unicodeChunkSize = 16

    private static let keyCodeTable: [String: CGKeyCode] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7,
        "c": 8, "v": 9, "b": 11, "q": 12, "w": 13, "e": 14, "r": 15,
        "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22,
        "5": 23, "=": 24, "9": 25, "7": 26, "-": 27, "8": 28, "0": 29,
        "]": 30, "o": 31, "u": 32, "[": 33, "i": 34, "p": 35, "return": 36,
        "l": 37, "j": 38, "'": 39, "k": 40, ";": 41, "\\": 42, ",": 43,
        "/": 44, "n": 45, "m": 46, ".": 47, "tab": 48, "space": 49, "`": 50,
        "delete": 51, "escape": 53, "f17": 64, "f18": 79, "f19": 80, "f20": 90,
        "f5": 96, "f6": 97, "f7": 98, "f3": 99, "f8": 100, "f9": 101,
        "f11": 103, "f13": 105, "f16": 106, "f14": 107, "f10": 109,
        "f12": 111, "f15": 113, "home": 115, "pageup": 116, "forwarddelete": 117,
        "f4": 118, "end": 119, "f2": 120, "pagedown": 121, "f1": 122,
        "left": 123, "right": 124, "down": 125, "up": 126
    ]

    public static func keyCode(for rawKey: String) -> CGKeyCode? {
        let trimmed = rawKey.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if trimmed == "forwarddelete" {
            return keyCodeTable["forwarddelete"]
        }
        let normalized = SafetyGuards.normalizeKeyName(trimmed)
        if normalized == " " {
            return keyCodeTable["space"]
        }
        return keyCodeTable[normalized]
    }

    public static func eventFlags(for modifiers: [String]) throws -> CGEventFlags {
        var flags: CGEventFlags = []
        for raw in modifiers {
            guard let modifier = KeyModifier.parse(raw) else {
                throw HelperError(
                    code: .invalidParams,
                    message: "unknown key modifier '\(raw)'"
                )
            }
            switch modifier {
            case .command:
                flags.insert(.maskCommand)
            case .shift:
                flags.insert(.maskShift)
            case .option:
                flags.insert(.maskAlternate)
            case .control:
                flags.insert(.maskControl)
            }
        }
        return flags
    }

    public static func click(
        at point: CGPoint,
        button: MouseButtonKind,
        doubleClick: Bool,
        doubleClickInterval: TimeInterval = defaultDoubleClickInterval,
        eventPoster: any HIDEventPosting = CGHIDEventPoster.shared,
        focusGuard: InputFocusGuard? = nil
    ) throws {
        let clickCount = doubleClick ? 2 : 1
        for step in 1...clickCount {
            if step == 1 {
                try focusGuard?.verify(at: point)
                try eventPoster.postMouseMove(to: point, button: button)
            }
            try focusGuard?.verify(at: point)
            try eventPoster.postMouseClick(
                at: point,
                button: button,
                clickState: Int64(step)
            )
            if step < clickCount {
                Thread.sleep(forTimeInterval: doubleClickInterval)
            }
        }
    }

    public static func typeText(
        _ text: String,
        eventPoster: any HIDEventPosting = CGHIDEventPoster.shared,
        focusGuard: InputFocusGuard? = nil
    ) throws {
        if text.isEmpty {
            try focusGuard?.verify()
            return
        }
        var pendingUTF16: [UniChar] = []

        func flushPending() throws {
            guard !pendingUTF16.isEmpty else {
                return
            }
            var offset = 0
            while offset < pendingUTF16.count {
                var end = min(offset + unicodeChunkSize, pendingUTF16.count)
                if end > offset + 1,
                   end < pendingUTF16.count,
                   UTF16.isLeadSurrogate(pendingUTF16[end - 1]) {
                    end -= 1
                }
                let chunk = Array(pendingUTF16[offset..<end])
                try focusGuard?.verify()
                try eventPoster.postUnicodeChunk(chunk)
                offset = end
            }
            pendingUTF16.removeAll(keepingCapacity: true)
        }

        for scalar in text.unicodeScalars {
            if scalar == "\n" {
                try flushPending()
                try focusGuard?.verify()
                try eventPoster.postKeyCode(36, flags: [])
            } else if scalar == "\t" {
                try flushPending()
                try focusGuard?.verify()
                try eventPoster.postKeyCode(48, flags: [])
            } else {
                pendingUTF16.append(contentsOf: scalar.utf16)
            }
        }
        try flushPending()
    }

    public static func pressKey(
        key: String,
        modifiers: [String],
        eventPoster: any HIDEventPosting = CGHIDEventPoster.shared,
        focusGuard: InputFocusGuard? = nil
    ) throws {
        guard let virtualKey = keyCode(for: key) else {
            throw HelperError(code: .invalidParams, message: "unsupported key '\(key)'")
        }
        let flags = try eventFlags(for: modifiers)
        try focusGuard?.verify()
        try eventPoster.postKeyCode(virtualKey, flags: flags)
    }

    public static func scroll(
        at point: CGPoint,
        deltaX: Double,
        deltaY: Double,
        eventPoster: any HIDEventPosting = CGHIDEventPoster.shared,
        focusGuard: InputFocusGuard? = nil
    ) throws {
        try focusGuard?.verify(at: point)
        try eventPoster.postScroll(at: point, deltaX: deltaX, deltaY: deltaY)
    }
}
