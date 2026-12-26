import Foundation

/// 조용한 시간: a daily window (minutes since midnight) in which local notifications stay silent.
/// The window may wrap past midnight (22:00 ~ 07:00).
public struct QuietHours: Sendable, Equatable {
    public static let defaultStartMinute = 22 * 60
    public static let defaultEndMinute = 7 * 60

    public var isEnabled: Bool
    public var startMinute: Int
    public var endMinute: Int

    public init(isEnabled: Bool = true, startMinute: Int = QuietHours.defaultStartMinute, endMinute: Int = QuietHours.defaultEndMinute) {
        self.isEnabled = isEnabled
        self.startMinute = Self.clamp(startMinute)
        self.endMinute = Self.clamp(endMinute)
    }

    private static func clamp(_ minute: Int) -> Int { min(max(minute, 0), 24 * 60 - 1) }

    /// True when `date` falls inside the window. Start is inclusive, end exclusive; equal ends mean an empty window.
    public func contains(_ date: Date, calendar: Calendar = .current) -> Bool {
        guard isEnabled, startMinute != endMinute else { return false }
        let parts = calendar.dateComponents([.hour, .minute], from: date)
        let minute = (parts.hour ?? 0) * 60 + (parts.minute ?? 0)
        if startMinute < endMinute { return minute >= startMinute && minute < endMinute }
        return minute >= startMinute || minute < endMinute
    }

    public static func label(minute: Int) -> String {
        String(format: "%02d:%02d", minute / 60, minute % 60)
    }

    /// "22:00 ~ 07:00", or "꺼짐".
    public var summary: String {
        isEnabled ? "\(Self.label(minute: startMinute)) ~ \(Self.label(minute: endMinute))" : "꺼짐"
    }

    public func schedule(timeZoneIdentifier: String) -> QuietHoursSchedule {
        QuietHoursSchedule(
            enabled: isEnabled,
            start: Self.label(minute: startMinute),
            end: Self.label(minute: endMinute),
            timezone: timeZoneIdentifier
        )
    }
}

public struct QuietHoursSchedule: Sendable, Equatable {
    public let enabled: Bool
    public let start: String
    public let end: String
    public let timezone: String

    public init(enabled: Bool, start: String, end: String, timezone: String) {
        self.enabled = enabled
        self.start = start
        self.end = end
        self.timezone = timezone
    }
}
