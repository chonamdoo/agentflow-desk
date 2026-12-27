import Foundation

public enum HostPressureSnoozeChoice: String, CaseIterable, Sendable, Equatable {
    case untilCleared
    case oneHour

    public var labelKo: String {
        switch self {
        case .untilCleared: return "풀릴 때까지"
        case .oneHour: return "1시간"
        }
    }
}

public struct HostPressureSnooze: Codable, Sendable, Equatable {
    public static let oneHour: TimeInterval = 3600
    public static let calmInterval: TimeInterval = 180

    public let kind: HostPressureKind
    public let startedAt: Date
    public let expiresAt: Date?
    public private(set) var calmSince: Date?

    public init?(kind: HostPressureKind, choice: HostPressureSnoozeChoice, now: Date) {
        guard kind != .disk else { return nil }
        self.kind = kind
        self.startedAt = now
        self.expiresAt = choice == .oneHour ? now.addingTimeInterval(Self.oneHour) : nil
    }

    public func observing(_ current: HostPressureKind?, now: Date) -> HostPressureSnooze? {
        guard kind != .disk, now >= startedAt else { return nil }
        if let expiresAt {
            guard now < expiresAt else { return nil }
        } else if let calmSince, now.timeIntervalSince(calmSince) >= Self.calmInterval {
            return nil
        }
        var next = self
        guard let current else {
            next.calmSince = calmSince ?? now
            return next
        }
        guard current == kind else { return nil }
        next.calmSince = nil
        return next
    }

    public func hides(_ current: HostPressureKind, now: Date) -> Bool {
        current == kind && observing(current, now: now) != nil
    }
}
