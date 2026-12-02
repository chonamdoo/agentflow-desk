import Foundation

public struct VerificationSnapshot: Sendable, Equatable {
    public let windowTitle: String
    public let focusedRole: String
    public let focusedTitle: String
    public let focusedValue: String
    public let focusedCharCount: Int?
    public let targetValue: String?
    public let targetCharCount: Int?
    public let targetFocused: Bool?

    public init(
        windowTitle: String = "",
        focusedRole: String = "",
        focusedTitle: String = "",
        focusedValue: String = "",
        focusedCharCount: Int? = nil,
        targetValue: String? = nil,
        targetCharCount: Int? = nil,
        targetFocused: Bool? = nil
    ) {
        self.windowTitle = windowTitle
        self.focusedRole = focusedRole
        self.focusedTitle = focusedTitle
        self.focusedValue = focusedValue
        self.focusedCharCount = focusedCharCount
        self.targetValue = targetValue
        self.targetCharCount = targetCharCount
        self.targetFocused = targetFocused
    }
}

public enum PostActionVerifier {
    public static let defaultTimeout: TimeInterval = 1.0
    public static let defaultPollInterval: TimeInterval = 0.1

    public static func waitForChange(
        baseline: VerificationSnapshot,
        expectedTargetValue: String? = nil,
        expectedTargetCharCount: Int? = nil,
        timeout: TimeInterval = defaultTimeout,
        pollInterval: TimeInterval = defaultPollInterval,
        probe: () -> VerificationSnapshot
    ) -> Bool {
        let clampedTimeout = max(0, timeout)
        let clampedInterval = max(0.01, min(pollInterval, max(0.01, clampedTimeout)))
        let deadline = Date().addingTimeInterval(clampedTimeout)

        while true {
            let current = probe()
            if let expectedTargetCharCount {
                if let currentCount = current.targetCharCount,
                   currentCount == expectedTargetCharCount,
                   baseline.targetCharCount != expectedTargetCharCount {
                    return true
                }
            } else if let expectedTargetValue {
                if current.targetValue == expectedTargetValue {
                    return true
                }
            } else if current != baseline {
                return true
            }

            let remaining = deadline.timeIntervalSinceNow
            if remaining <= 0 {
                return false
            }
            Thread.sleep(forTimeInterval: min(clampedInterval, remaining))
        }
    }
}
