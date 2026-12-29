import Foundation

public enum SchedulePreviewError: Error, Equatable, Sendable {
    case invalidTimezone(String)
    case invalidTimeOfDay(String)
    case invalidDayOfMonth(Int)
    case invalidDaysOfWeek
    case invalidCron(String)
    case noUpcomingRuns

    public var messageKo: String {
        switch self {
        case .invalidTimezone:
            return "올바른 시간대를 선택해 주세요."
        case .invalidTimeOfDay:
            return "실행 시각은 HH:MM 형식(00:00~23:59)으로 입력해 주세요."
        case .invalidDayOfMonth:
            return "매월 실행일은 1일부터 31일 사이로 입력해 주세요."
        case .invalidDaysOfWeek:
            return "매주 실행할 요일을 1개 이상 선택해 주세요."
        case .invalidCron(let reason):
            return reason
        case .noUpcomingRuns:
            return "설정한 조건으로 앞으로의 실행 시각을 계산할 수 없어요."
        }
    }
}

public struct ScheduleDraftInput: Sendable, Equatable {
    public var title: String
    public var botId: String
    public var promptMd: String
    public var scheduleMode: String
    public var timeOfDay: String
    public var daysOfWeek: Set<Int>
    public var dayOfMonth: Int
    public var cron: String
    public var timezone: String
    public var deepDrill: Bool

    public init(
        title: String = "",
        botId: String = "",
        promptMd: String = "",
        scheduleMode: String = "daily",
        timeOfDay: String = "22:00",
        daysOfWeek: Set<Int> = [1],
        dayOfMonth: Int = 1,
        cron: String = "",
        timezone: String = "Asia/Seoul",
        deepDrill: Bool = false
    ) {
        self.title = title
        self.botId = botId
        self.promptMd = promptMd
        self.scheduleMode = scheduleMode
        self.timeOfDay = timeOfDay
        self.daysOfWeek = daysOfWeek
        self.dayOfMonth = dayOfMonth
        self.cron = cron
        self.timezone = timezone
        self.deepDrill = deepDrill
    }

    public static func from(
        draft: ParsedScheduleDraft,
        botId: String,
        fallbackTimezone: String,
        deepDrillOverride: Bool? = nil
    ) -> ScheduleDraftInput {
        let validDays = Set(draft.daysOfWeek.filter { (0...6).contains($0) })
        let resolvedTz = SchedulePreviewCalculator.normalizedTimezone(
            draft.timezone,
            fallback: fallbackTimezone
        )
        let resolvedDom = draft.dayOfMonth.map { max(1, min(31, $0)) } ?? 1
        return ScheduleDraftInput(
            title: draft.title,
            botId: botId,
            promptMd: draft.promptMd,
            scheduleMode: draft.scheduleMode,
            timeOfDay: draft.timeOfDay ?? "22:00",
            daysOfWeek: validDays.isEmpty ? [1] : validDays,
            dayOfMonth: resolvedDom,
            cron: draft.cron ?? "",
            timezone: resolvedTz,
            deepDrill: deepDrillOverride ?? draft.deepDrill
        )
    }

    public static func from(
        routine: BotRoutineSummary,
        fallbackTimezone: String
    ) -> ScheduleDraftInput {
        let validDays = Set(routine.daysOfWeek.filter { (0...6).contains($0) })
        let resolvedTz = SchedulePreviewCalculator.normalizedTimezone(
            routine.timezone,
            fallback: fallbackTimezone
        )
        let resolvedDom = routine.dayOfMonth.map { max(1, min(31, $0)) } ?? 1
        return ScheduleDraftInput(
            title: routine.title ?? "",
            botId: routine.botId,
            promptMd: routine.promptMd ?? "",
            scheduleMode: routine.scheduleMode ?? "daily",
            timeOfDay: routine.timeOfDay ?? "22:00",
            daysOfWeek: validDays.isEmpty ? [1] : validDays,
            dayOfMonth: resolvedDom,
            cron: routine.cron ?? "",
            timezone: resolvedTz,
            deepDrill: routine.deepDrill
        )
    }

    public func effectiveDaysOfWeek() -> [Int]? {
        switch scheduleMode {
        case "weekly":
            let chosen = daysOfWeek.filter { (0...6).contains($0) }.sorted()
            return chosen.isEmpty ? nil : chosen
        case "weekdays":
            return [1, 2, 3, 4, 5]
        default:
            return nil
        }
    }

    public func effectiveDayOfMonth() -> Int? {
        scheduleMode == "monthly" ? dayOfMonth : nil
    }

    public func effectiveCron() -> String? {
        switch SchedulePreviewCalculator.resolveCron(
            mode: scheduleMode,
            timeOfDay: timeOfDay,
            daysOfWeek: effectiveDaysOfWeek(),
            dayOfMonth: effectiveDayOfMonth(),
            customCron: cron
        ) {
        case .success(let expr):
            return expr
        case .failure:
            return nil
        }
    }

    public func makeWriteSpec(paused: Bool) -> RoutineWriteSpec {
        let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanPrompt = promptMd.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanTime = timeOfDay.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanTz = timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        return RoutineWriteSpec(
            title: cleanTitle.isEmpty ? String(cleanPrompt.prefix(48)) : cleanTitle,
            promptMd: cleanPrompt.isEmpty ? cleanTitle : cleanPrompt,
            scheduleMode: scheduleMode,
            timeOfDay: scheduleMode == "custom" ? nil : cleanTime,
            daysOfWeek: effectiveDaysOfWeek(),
            dayOfMonth: effectiveDayOfMonth(),
            cron: effectiveCron(),
            timezone: cleanTz.isEmpty ? "Asia/Seoul" : cleanTz,
            deepDrill: deepDrill,
            paused: paused
        )
    }
}

public enum SchedulePreviewCalculator {
    public static let commonTimezones: [String] = [
        "Asia/Seoul",
        "Asia/Tokyo",
        "Asia/Singapore",
        "UTC",
        "America/Los_Angeles",
        "America/New_York",
        "Europe/London",
        "Europe/Berlin",
    ]

    public static func normalizedTimezone(_ raw: String?, fallback: String) -> String {
        if let raw {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty, TimeZone(identifier: trimmed) != nil {
                return trimmed
            }
        }
        let fallbackTrimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
        if !fallbackTrimmed.isEmpty, TimeZone(identifier: fallbackTrimmed) != nil {
            return fallbackTrimmed
        }
        return "Asia/Seoul"
    }

    public static func selectableTimezones(including candidates: [String?]) -> [String] {
        var result: [String] = []
        for candidate in candidates + commonTimezones.map(Optional.some) {
            guard let raw = candidate?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !raw.isEmpty,
                  TimeZone(identifier: raw) != nil,
                  !result.contains(raw) else {
                continue
            }
            result.append(raw)
        }
        return result.isEmpty ? ["Asia/Seoul", "UTC"] : result
    }

    public static func tzOffsetMinutes(for timezoneIdentifier: String, at date: Date = Date()) -> Int {
        let tz = TimeZone(identifier: timezoneIdentifier.trimmingCharacters(in: .whitespacesAndNewlines))
            ?? .current
        return tz.secondsFromGMT(for: date) / 60
    }

    public static func parseTimeOfDay(_ raw: String) -> (hour: Int, minute: Int)? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = trimmed.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 2,
              let hour = Int(parts[0]),
              let minute = Int(parts[1]),
              (0...23).contains(hour),
              (0...59).contains(minute) else {
            return nil
        }
        return (hour, minute)
    }

    public static func buildPresetCron(
        mode: String,
        timeOfDay: String,
        daysOfWeek: [Int]?,
        dayOfMonth: Int?
    ) -> String? {
        guard let (h, m) = parseTimeOfDay(timeOfDay) else { return nil }
        switch mode {
        case "weekdays":
            return "\(m) \(h) * * 1-5"
        case "weekly":
            let valid = (daysOfWeek ?? []).filter { (0...6).contains($0) }.sorted()
            guard !valid.isEmpty else { return nil }
            let csv = valid.map(String.init).joined(separator: ",")
            return "\(m) \(h) * * \(csv)"
        case "monthly":
            guard let dom = dayOfMonth, (1...31).contains(dom) else { return nil }
            return "\(m) \(h) \(dom) * *"
        case "daily":
            return "\(m) \(h) * * *"
        default:
            return nil
        }
    }

    public static func resolveCron(
        mode: String,
        timeOfDay: String,
        daysOfWeek: [Int]?,
        dayOfMonth: Int?,
        customCron: String
    ) -> Result<String, SchedulePreviewError> {
        if mode == "custom" {
            let trimmed = customCron.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else {
                return .failure(.invalidCron("cron 식을 입력해 주세요."))
            }
            return parseCron(trimmed).map { _ in trimmed }
        }
        guard parseTimeOfDay(timeOfDay) != nil else {
            return .failure(.invalidTimeOfDay(timeOfDay))
        }
        if mode == "weekly" {
            let valid = (daysOfWeek ?? []).filter { (0...6).contains($0) }
            guard !valid.isEmpty else {
                return .failure(.invalidDaysOfWeek)
            }
        }
        if mode == "monthly" {
            let dom = dayOfMonth ?? 1
            guard (1...31).contains(dom) else {
                return .failure(.invalidDayOfMonth(dom))
            }
        }
        guard let expr = buildPresetCron(
            mode: mode,
            timeOfDay: timeOfDay,
            daysOfWeek: daysOfWeek,
            dayOfMonth: dayOfMonth
        ) else {
            return .failure(.invalidCron("반복 일정을 해석할 수 없어요."))
        }
        return .success(expr)
    }

    public static func nextRuns(
        for routine: BotRoutineSummary,
        fallbackTimezone: String = "Asia/Seoul",
        from: Date = Date(),
        count: Int = 3
    ) -> Result<[Date], SchedulePreviewError> {
        let draft = ScheduleDraftInput.from(routine: routine, fallbackTimezone: fallbackTimezone)
        if let rawCron = routine.cron?.trimmingCharacters(in: .whitespacesAndNewlines), !rawCron.isEmpty {
            return nextRuns(
                mode: "custom",
                timeOfDay: draft.timeOfDay,
                daysOfWeek: draft.effectiveDaysOfWeek(),
                dayOfMonth: draft.effectiveDayOfMonth(),
                customCron: rawCron,
                timezone: draft.timezone,
                from: from,
                count: count
            )
        }
        return nextRuns(
            mode: draft.scheduleMode,
            timeOfDay: draft.timeOfDay,
            daysOfWeek: draft.effectiveDaysOfWeek(),
            dayOfMonth: draft.effectiveDayOfMonth(),
            customCron: draft.cron,
            timezone: draft.timezone,
            from: from,
            count: count
        )
    }

    public static func nextRuns(
        mode: String,
        timeOfDay: String,
        daysOfWeek: [Int]?,
        dayOfMonth: Int?,
        customCron: String,
        timezone: String,
        from: Date = Date(),
        count: Int = 3
    ) -> Result<[Date], SchedulePreviewError> {
        let cleanTz = timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanTz.isEmpty, let tz = TimeZone(identifier: cleanTz) else {
            return .failure(.invalidTimezone(timezone))
        }
        guard count > 0 else { return .success([]) }
        let exprResult = resolveCron(
            mode: mode,
            timeOfDay: timeOfDay,
            daysOfWeek: daysOfWeek,
            dayOfMonth: dayOfMonth,
            customCron: customCron
        )
        guard case .success(let expr) = exprResult else {
            if case .failure(let error) = exprResult { return .failure(error) }
            return .failure(.invalidCron("반복 일정을 해석할 수 없어요."))
        }
        let parsedResult = parseCron(expr)
        guard case .success(let schedule) = parsedResult else {
            if case .failure(let error) = parsedResult { return .failure(error) }
            return .failure(.invalidCron("cron 식을 해석할 수 없어요."))
        }

        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = tz
        let startTimestamp = floor(from.timeIntervalSince1970 / 60.0) * 60.0 + 60.0
        var cursor = Date(timeIntervalSince1970: startTimestamp)
        guard let limit = calendar.date(byAdding: .year, value: 4, to: cursor) else {
            return .failure(.noUpcomingRuns)
        }

        var results: [Date] = []
        var iterations = 0
        let maxIterations = 250_000
        while cursor <= limit && results.count < count && iterations < maxIterations {
            iterations += 1
            let comps = calendar.dateComponents([.year, .month, .day, .hour, .minute, .weekday], from: cursor)
            guard let year = comps.year,
                  let month = comps.month,
                  let day = comps.day,
                  let hour = comps.hour,
                  let minute = comps.minute,
                  let weekday = comps.weekday else {
                break
            }

            if !schedule.months.contains(month) {
                var nextComps = DateComponents(year: year, month: month, day: 1, hour: 0, minute: 0)
                if let monthStart = calendar.date(from: nextComps),
                   let nextMonth = calendar.date(byAdding: .month, value: 1, to: monthStart),
                   nextMonth > cursor {
                    cursor = nextMonth
                } else {
                    nextComps.month = month + 1
                    cursor = calendar.date(from: nextComps).flatMap { $0 > cursor ? $0 : nil }
                        ?? cursor.addingTimeInterval(60)
                }
                continue
            }

            let dow = (weekday - 1 + 7) % 7
            let domMatches = schedule.daysOfMonth.contains(day)
            let dowMatches = schedule.daysOfWeek.contains(dow)
            let dayMatches: Bool
            if schedule.domIsWildcard || schedule.dowIsWildcard {
                dayMatches = domMatches && dowMatches
            } else {
                dayMatches = domMatches || dowMatches
            }
            if !dayMatches {
                let dayStart = calendar.startOfDay(for: cursor)
                cursor = calendar.date(byAdding: .day, value: 1, to: dayStart).flatMap { $0 > cursor ? $0 : nil }
                    ?? cursor.addingTimeInterval(60)
                continue
            }

            if !schedule.hours.contains(hour) {
                let hourComps = DateComponents(year: year, month: month, day: day, hour: hour, minute: 0)
                let nextHour = calendar.date(from: hourComps).flatMap { calendar.date(byAdding: .hour, value: 1, to: $0) }
                cursor = nextHour.flatMap { $0 > cursor ? $0 : nil }
                    ?? cursor.addingTimeInterval(60)
                continue
            }

            if !schedule.minutes.contains(minute) {
                cursor = calendar.date(byAdding: .minute, value: 1, to: cursor).flatMap { $0 > cursor ? $0 : nil }
                    ?? cursor.addingTimeInterval(60)
                continue
            }

            results.append(cursor)
            cursor = cursor.addingTimeInterval(60)
        }

        return results.isEmpty ? .failure(.noUpcomingRuns) : .success(results)
    }

    public static func formatRun(_ date: Date, timezone: String) -> String {
        let tz = TimeZone(identifier: timezone.trimmingCharacters(in: .whitespacesAndNewlines)) ?? .current
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = tz
        let parts = calendar.dateComponents([.year, .month, .day, .hour, .minute], from: date)
        let weekday = ScheduleCalendarWindow.weekdayLabel(of: date, calendar: calendar)
        return String(
            format: "%04d-%02d-%02d (%@) %02d:%02d %@",
            parts.year ?? 0,
            parts.month ?? 0,
            parts.day ?? 0,
            weekday,
            parts.hour ?? 0,
            parts.minute ?? 0,
            tz.identifier
        )
    }

    private struct ParsedCron {
        let minutes: Set<Int>
        let hours: Set<Int>
        let daysOfMonth: Set<Int>
        let months: Set<Int>
        let daysOfWeek: Set<Int>
        let domIsWildcard: Bool
        let dowIsWildcard: Bool
    }

    private static func parseCron(_ raw: String) -> Result<ParsedCron, SchedulePreviewError> {
        let parts = raw.split(whereSeparator: \.isWhitespace).map(String.init)
        guard parts.count == 5 else {
            return .failure(.invalidCron("cron 식은 5개 항목(분 시 일 월 요일)으로 입력해 주세요."))
        }
        guard let minutes = parseField(parts[0], range: 0...59, isDayOfWeek: false),
              let hours = parseField(parts[1], range: 0...23, isDayOfWeek: false),
              let daysOfMonth = parseField(parts[2], range: 1...31, isDayOfWeek: false),
              let months = parseField(parts[3], range: 1...12, isDayOfWeek: false),
              let daysOfWeek = parseField(parts[4], range: 0...7, isDayOfWeek: true) else {
            return .failure(.invalidCron("cron 식 형식을 확인해 주세요."))
        }
        return .success(
            ParsedCron(
                minutes: minutes,
                hours: hours,
                daysOfMonth: daysOfMonth,
                months: months,
                daysOfWeek: daysOfWeek,
                domIsWildcard: parts[2] == "*",
                dowIsWildcard: parts[4] == "*"
            )
        )
    }

    private static func parseField(
        _ raw: String,
        range: ClosedRange<Int>,
        isDayOfWeek: Bool
    ) -> Set<Int>? {
        var values: Set<Int> = []
        let items = raw.split(separator: ",", omittingEmptySubsequences: false)
        guard !items.isEmpty else { return nil }
        for itemSub in items {
            let item = String(itemSub)
            guard !item.isEmpty else { return nil }
            let stepParts = item.split(separator: "/", omittingEmptySubsequences: false)
            guard stepParts.count == 1 || stepParts.count == 2 else { return nil }
            let step: Int
            if stepParts.count == 2 {
                guard let parsedStep = Int(stepParts[1]), parsedStep >= 1 else { return nil }
                step = parsedStep
            } else {
                step = 1
            }

            let base = String(stepParts[0])
            let lower: Int
            let upper: Int
            if base == "*" {
                lower = range.lowerBound
                upper = range.upperBound
            } else if base.contains("-") {
                let bounds = base.split(separator: "-", omittingEmptySubsequences: false)
                guard bounds.count == 2,
                      let start = Int(bounds[0]),
                      let end = Int(bounds[1]),
                      range.contains(start),
                      range.contains(end),
                      start <= end else {
                    return nil
                }
                lower = start
                upper = end
            } else {
                guard let single = Int(base), range.contains(single) else { return nil }
                if stepParts.count == 2 {
                    lower = single
                    upper = range.upperBound
                } else {
                    lower = single
                    upper = single
                }
            }

            var value = lower
            while value <= upper {
                values.insert(isDayOfWeek && value == 7 ? 0 : value)
                value += step
            }
        }
        return values.isEmpty ? nil : values
    }
}
