import Foundation

public struct BotPageDeadline: Sendable, Equatable, Hashable {
    public static let recheckInterval: Duration = .seconds(15)
    private static let serverDatePrecisionMillis: Int64 = 999

    public let lifetime: Duration
    public let requestedAt: Date
    public let requestedInstant: ContinuousClock.Instant

    public init?(expiresAt: Int64?, serverDate: Date?, requestedAt: Date, requestedInstant: ContinuousClock.Instant) {
        guard let expiresAt else { return nil }
        let basis = serverDate.map { Int64($0.timeIntervalSince1970 * 1000) + Self.serverDatePrecisionMillis }
            ?? Int64(requestedAt.timeIntervalSince1970 * 1000)
        self.lifetime = .milliseconds(expiresAt - basis)
        self.requestedAt = requestedAt
        self.requestedInstant = requestedInstant
    }

    public func remaining(at now: Date = Date(), instant: ContinuousClock.Instant = .now) -> Duration {
        let wall = Duration.milliseconds(Int64(now.timeIntervalSince(requestedAt) * 1000))
        return lifetime - max(wall, requestedInstant.duration(to: instant), .zero)
    }

    public static func serverDate(fromHeader value: String) -> Date? {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.dateFormat = "EEE, dd MMM yyyy HH:mm:ss zzz"
        return formatter.date(from: value)
    }
}
