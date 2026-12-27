import Foundation

public struct HostLinkState: Sendable, Equatable {
    public enum Phase: Sendable, Equatable {
        case connected
        case reconnecting
        case failed
    }

    public static let quietInterval: TimeInterval = 2
    public static let retryWindow: TimeInterval = 30

    public private(set) var lostAt: Date?
    public private(set) var lastConfirmedAt: Date?
    private var retryStartedAt: Date?
    private var hasNetwork = true

    public init() {}

    public mutating func confirm(at now: Date) {
        lastConfirmedAt = now
        guard hasNetwork else { return }
        lostAt = nil
        retryStartedAt = nil
    }

    public mutating func lose(at now: Date) {
        guard lostAt == nil else { return }
        lostAt = now
        retryStartedAt = now
    }

    public mutating func networkChanged(isOnline: Bool, at now: Date) {
        guard hasNetwork != isOnline else { return }
        hasNetwork = isOnline
        if isOnline {
            retry(at: now)
        } else {
            lose(at: now)
        }
    }

    public mutating func retry(at now: Date) {
        guard lostAt != nil else { return }
        retryStartedAt = now
    }

    public mutating func resume(at now: Date) {
        guard lostAt != nil else { return }
        lostAt = now
        retryStartedAt = now
    }

    public func phase(at now: Date) -> Phase {
        guard let lostAt, let retryStartedAt else { return .connected }
        guard hasNetwork else { return .failed }
        if now.timeIntervalSince(lostAt) < Self.quietInterval { return .connected }
        return now.timeIntervalSince(retryStartedAt) < Self.retryWindow ? .reconnecting : .failed
    }

    public func nextChange(after now: Date) -> Date? {
        guard let lostAt, let retryStartedAt, hasNetwork else { return nil }
        return [
            lostAt.addingTimeInterval(Self.quietInterval),
            retryStartedAt.addingTimeInterval(Self.retryWindow)
        ]
        .filter { $0 > now }
        .min()
    }
}
