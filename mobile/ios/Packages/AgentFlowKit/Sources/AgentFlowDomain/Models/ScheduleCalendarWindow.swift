import Foundation

public enum ScheduleCalendarRange: String, CaseIterable, Identifiable, Sendable {
    case day
    case week
    case month

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .day: return "일간"
        case .week: return "주간"
        case .month: return "월간"
        }
    }

    public var emptyTitle: String {
        switch self {
        case .day: return "이 날에는 예정된 실행이 없습니다"
        case .week: return "이번 주에는 예정된 실행이 없습니다"
        case .month: return "이 달에는 예정된 실행이 없습니다"
        }
    }
}

public struct ScheduleCalendarOccurrence: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let routineId: String
    public let botId: String
    public let botName: String
    public let title: String
    public let scheduledAtMs: Int64
    public let status: String
    public let runId: String?
    public let scheduleSummary: String

    public init(
        id: String,
        routineId: String,
        botId: String,
        botName: String,
        title: String,
        scheduledAtMs: Int64,
        status: String,
        runId: String? = nil,
        scheduleSummary: String = ""
    ) {
        self.id = id
        self.routineId = routineId
        self.botId = botId
        self.botName = botName
        self.title = title
        self.scheduledAtMs = scheduledAtMs
        self.status = status
        self.runId = runId
        self.scheduleSummary = scheduleSummary
    }

    public var scheduledAt: Date {
        Date(timeIntervalSince1970: Double(scheduledAtMs) / 1000.0)
    }

    public var isPaused: Bool { status.lowercased() == "paused" }

    public var statusLabel: String {
        switch status.lowercased() {
        case "running": return "실행 중"
        case "completed": return "완료"
        case "failed": return "실패"
        case "paused": return "일시정지"
        case "needs_you": return "확인 필요"
        default: return "예정"
        }
    }

    public var statusTone: StatusTone {
        switch status.lowercased() {
        case "running": return .running
        case "completed": return .done
        case "failed": return .failed
        case "paused", "needs_you": return .needs
        default: return .idle
        }
    }
}

public struct ScheduleCalendarWindow: Sendable, Equatable {
    public let range: ScheduleCalendarRange
    public let selectedDay: Date
    public let start: Date
    public let end: Date

    private static let weekdayLabels = ["일", "월", "화", "수", "목", "금", "토"]

    public init(range: ScheduleCalendarRange, containing date: Date, calendar: Calendar) {
        let day = calendar.startOfDay(for: date)
        let start: Date
        let end: Date
        switch range {
        case .day:
            start = day
            end = calendar.date(byAdding: .day, value: 1, to: day) ?? day
        case .week:
            start = Self.mondayOnOrBefore(day, calendar: calendar)
            end = calendar.date(byAdding: .day, value: 7, to: start) ?? start
        case .month:
            let parts = calendar.dateComponents([.year, .month], from: day)
            start = calendar.date(from: parts) ?? day
            end = calendar.date(byAdding: .month, value: 1, to: start) ?? start
        }
        self.range = range
        self.selectedDay = day
        self.start = start
        self.end = end
    }

    public var startMs: Int64 { Int64((start.timeIntervalSince1970 * 1000).rounded()) }
    public var endMs: Int64 { Int64((end.timeIntervalSince1970 * 1000).rounded()) }
    public var loadKey: String { "\(range.rawValue):\(startMs):\(endMs)" }

    public func days(calendar: Calendar) -> [Date] {
        var result: [Date] = []
        var cursor = start
        while cursor < end {
            result.append(cursor)
            guard let next = calendar.date(byAdding: .day, value: 1, to: cursor) else { break }
            cursor = next
        }
        return result
    }

    public func monthGrid(calendar: Calendar) -> [Date?] {
        let monthDays = days(calendar: calendar)
        guard let first = monthDays.first else { return [] }
        let leading = Self.mondayIndex(of: first, calendar: calendar)
        var cells: [Date?] = Array(repeating: nil, count: leading)
        cells.append(contentsOf: monthDays.map { Optional($0) })
        let trailing = (7 - cells.count % 7) % 7
        cells.append(contentsOf: Array(repeating: nil, count: trailing))
        return cells
    }

    public func shifted(by steps: Int, calendar: Calendar) -> ScheduleCalendarWindow {
        let component: Calendar.Component
        switch range {
        case .day: component = .day
        case .week: component = .weekOfYear
        case .month: component = .month
        }
        let moved = calendar.date(byAdding: component, value: steps, to: selectedDay) ?? selectedDay
        return ScheduleCalendarWindow(range: range, containing: moved, calendar: calendar)
    }

    public func selecting(_ day: Date, calendar: Calendar) -> ScheduleCalendarWindow {
        ScheduleCalendarWindow(range: range, containing: day, calendar: calendar)
    }

    public func switching(to range: ScheduleCalendarRange, calendar: Calendar) -> ScheduleCalendarWindow {
        ScheduleCalendarWindow(range: range, containing: selectedDay, calendar: calendar)
    }

    public func contains(_ date: Date) -> Bool {
        date >= start && date < end
    }

    public func title(calendar: Calendar) -> String {
        let s = calendar.dateComponents([.year, .month, .day, .weekday], from: start)
        let y = s.year ?? 0
        let m = s.month ?? 0
        let d = s.day ?? 0
        switch range {
        case .day:
            return "\(y)년 \(m)월 \(d)일 (\(Self.weekdayLabel(of: start, calendar: calendar)))"
        case .week:
            let last = calendar.date(byAdding: .day, value: -1, to: end) ?? start
            let e = calendar.dateComponents([.year, .month, .day], from: last)
            if e.year != s.year {
                return "\(y)년 \(m)월 \(d)일 – \(e.year ?? 0)년 \(e.month ?? 0)월 \(e.day ?? 0)일"
            }
            return "\(y)년 \(m)월 \(d)일 – \(e.month ?? 0)월 \(e.day ?? 0)일"
        case .month:
            return "\(y)년 \(m)월"
        }
    }

    public func emptyListTitle(for items: [ScheduleCalendarOccurrence]) -> String {
        range == .month && items.contains(where: { contains($0.scheduledAt) })
            ? ScheduleCalendarRange.day.emptyTitle
            : range.emptyTitle
    }

    public func occurrences(
        _ items: [ScheduleCalendarOccurrence],
        on day: Date,
        calendar: Calendar
    ) -> [ScheduleCalendarOccurrence] {
        items
            .filter { calendar.isDate($0.scheduledAt, inSameDayAs: day) }
            .sorted { $0.scheduledAtMs < $1.scheduledAtMs }
    }

    public func occurrencesInWindow(_ items: [ScheduleCalendarOccurrence]) -> [ScheduleCalendarOccurrence] {
        items
            .filter { contains($0.scheduledAt) }
            .sorted { $0.scheduledAtMs < $1.scheduledAtMs }
    }

    public static func weekdayLabel(of date: Date, calendar: Calendar) -> String {
        let weekday = calendar.component(.weekday, from: date)
        return weekdayLabels[(weekday - 1 + 7) % 7]
    }

    public static let mondayFirstWeekdayLabels = ["월", "화", "수", "목", "금", "토", "일"]

    static func mondayIndex(of date: Date, calendar: Calendar) -> Int {
        (calendar.component(.weekday, from: date) + 5) % 7
    }

    static func mondayOnOrBefore(_ day: Date, calendar: Calendar) -> Date {
        calendar.date(byAdding: .day, value: -mondayIndex(of: day, calendar: calendar), to: day) ?? day
    }
}
