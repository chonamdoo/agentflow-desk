import Foundation

public enum SchedulePreviewError: Error, Equatable, Sendable {
    case invalidTimezone(String)
    case invalidTimeOfDay(String)
    case invalidDayOfMonth(Int)
    case invalidDaysOfWeek
    case invalidCron(String)
    case nonRecurringMode(String)
    case unsupportedPreviewMode(String)
    case noUpcomingRuns

    public var isInformational: Bool {
        switch self {
        case .nonRecurringMode, .unsupportedPreviewMode:
            return true
        default:
            return false
        }
    }

    public var messageKo: String {
        switch self {
        case .invalidTimezone(let zone):
            let clean = zone.trimmingCharacters(in: .whitespacesAndNewlines)
            if clean.isEmpty {
                return "서버에서 지원하는 시간대 또는 UTC±HH:MM 형식을 선택해 주세요."
            }
            return "서버에서 아직 지원하지 않는 시간대(\(clean))라 다음 3회 미리보기를 표시할 수 없어요. 기존 시간대는 유지되며, 일정 시각을 바꾸려면 지원하는 시간대나 UTC±HH:MM을 선택해 주세요."
        case .invalidTimeOfDay:
            return "실행 시각은 HH:MM 형식(00:00~23:59)으로 입력해 주세요."
        case .invalidDayOfMonth:
            return "매월 실행일은 1일부터 31일 사이로 입력해 주세요."
        case .invalidDaysOfWeek:
            return "매주 실행할 요일을 1개 이상 선택해 주세요."
        case .invalidCron(let reason):
            return reason
        case .nonRecurringMode(let mode):
            switch mode {
            case "first_chat":
                return "첫 대화 때 시작되는 일정입니다."
            case "off":
                return "자동 반복이 꺼져 있는 일정입니다."
            default:
                return "자동 반복이 설정되지 않은 일정입니다."
            }
        case .unsupportedPreviewMode(let mode):
            if mode == "interval" {
                return "주기(interval) 방식 일정은 앱에서 다음 3회 미리보기를 계산하지 않으며 기존 설정을 유지합니다."
            }
            return "이 반복 방식(\(mode))은 앱에서 다음 3회 미리보기를 계산하지 않으며 기존 설정을 유지합니다."
        case .noUpcomingRuns:
            return "설정한 조건으로 앞으로의 실행 시각을 계산할 수 없어요."
        }
    }
}

public struct ScheduleDraftInput: Sendable, Equatable {
    public static let editableScheduleModes: [String] = [
        "daily",
        "weekdays",
        "weekly",
        "monthly",
        "custom",
    ]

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
        timeOfDay: String = "09:00",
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

    public static func normalizedMode(_ raw: String?, cron: String?) -> String {
        let trimmedMode = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        if !trimmedMode.isEmpty {
            return trimmedMode
        }
        let trimmedCron = cron?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !trimmedCron.isEmpty {
            return "custom"
        }
        return "daily"
    }

    public static func isEditableScheduleMode(_ mode: String) -> Bool {
        editableScheduleModes.contains(mode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())
    }

    public var isEditableMode: Bool {
        Self.isEditableScheduleMode(scheduleMode)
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
        let cleanCron = draft.cron?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let resolvedDom = draft.dayOfMonth.flatMap { (1...31).contains($0) ? $0 : nil }
            ?? SchedulePreviewCalculator.parseCronFixedDayOfMonth(cleanCron)
            ?? 1
        let resolvedMode = normalizedMode(draft.scheduleMode, cron: cleanCron)
        let resolvedDays: Set<Int>
        if resolvedMode == "weekly" && validDays.isEmpty {
            resolvedDays = [1, 2, 3, 4, 5]
        } else {
            resolvedDays = validDays.isEmpty ? [1] : validDays
        }
        let explicitTime = draft.timeOfDay?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedTime: String
        if let explicitTime, !explicitTime.isEmpty {
            resolvedTime = explicitTime
        } else if let cronTime = SchedulePreviewCalculator.parseCronFixedTime(cleanCron) {
            resolvedTime = cronTime
        } else {
            resolvedTime = resolvedMode == "custom" ? "" : "09:00"
        }
        return ScheduleDraftInput(
            title: draft.title,
            botId: botId,
            promptMd: draft.promptMd,
            scheduleMode: resolvedMode,
            timeOfDay: resolvedTime,
            daysOfWeek: resolvedDays,
            dayOfMonth: resolvedDom,
            cron: cleanCron,
            timezone: resolvedTz,
            deepDrill: deepDrillOverride ?? draft.deepDrill
        )
    }

    public static func from(
        routine: BotRoutineSummary,
        fallbackTimezone: String = ""
    ) -> ScheduleDraftInput {
        let validDays = Set(routine.daysOfWeek.filter { (0...6).contains($0) })
        let rawTz = routine.timezone?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let resolvedTz = rawTz.isEmpty ? fallbackTimezone.trimmingCharacters(in: .whitespacesAndNewlines) : rawTz
        let cleanCron = routine.cron?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let resolvedDom = routine.dayOfMonth.flatMap { (1...31).contains($0) ? $0 : nil }
            ?? SchedulePreviewCalculator.parseCronFixedDayOfMonth(cleanCron)
            ?? 1
        var resolvedMode = normalizedMode(routine.scheduleMode, cron: cleanCron)
        let resolvedDays: Set<Int>
        if resolvedMode == "weekly" && validDays.isEmpty {
            if !cleanCron.isEmpty {
                resolvedMode = "custom"
                resolvedDays = [1]
            } else {
                resolvedDays = [1, 2, 3, 4, 5]
            }
        } else {
            resolvedDays = validDays.isEmpty ? [1] : validDays
        }
        let explicitTime = routine.timeOfDay?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedTime: String
        if let explicitTime, !explicitTime.isEmpty {
            resolvedTime = explicitTime
        } else if let cronTime = SchedulePreviewCalculator.parseCronFixedTime(cleanCron) {
            resolvedTime = cronTime
        } else {
            resolvedTime = resolvedMode == "custom" ? "" : "09:00"
        }
        return ScheduleDraftInput(
            title: routine.title ?? "",
            botId: routine.botId,
            promptMd: routine.promptMd ?? "",
            scheduleMode: resolvedMode,
            timeOfDay: resolvedTime,
            daysOfWeek: resolvedDays,
            dayOfMonth: resolvedDom,
            cron: cleanCron,
            timezone: resolvedTz,
            deepDrill: routine.deepDrill
        )
    }

    public func mergingNaturalLanguageDraft(
        _ parsed: ParsedScheduleDraft,
        fallbackTimezone: String,
        preserveExistingContent: Bool,
        preserveDeepDrill: Bool
    ) -> (draft: ScheduleDraftInput, preservedContent: Bool) {
        let mapped = Self.from(
            draft: parsed,
            botId: botId,
            fallbackTimezone: fallbackTimezone
        )
        let hasExistingTitle = !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let hasExistingPrompt = !promptMd.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let nextTitle = hasExistingTitle ? title : mapped.title
        let nextPrompt = hasExistingPrompt ? promptMd : mapped.promptMd
        let keepDeepDrill = preserveExistingContent || preserveDeepDrill || hasExistingTitle || hasExistingPrompt
        let nextDeepDrill = keepDeepDrill ? deepDrill : mapped.deepDrill
        let rawParsedTz = parsed.timezone?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let currentOffset = SchedulePreviewCalculator.serverOffsetMinutes(for: timezone)
        let parsedOffset = SchedulePreviewCalculator.serverOffsetMinutes(for: rawParsedTz)
        let nextTz: String
        if rawParsedTz.isEmpty {
            nextTz = timezone
        } else if !timezone.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  let currentOffset,
                  let parsedOffset,
                  currentOffset == parsedOffset {
            nextTz = timezone
        } else {
            nextTz = mapped.timezone
        }
        let merged = ScheduleDraftInput(
            title: nextTitle,
            botId: botId,
            promptMd: nextPrompt,
            scheduleMode: isEditableMode ? mapped.scheduleMode : scheduleMode,
            timeOfDay: isEditableMode ? mapped.timeOfDay : timeOfDay,
            daysOfWeek: isEditableMode ? mapped.daysOfWeek : daysOfWeek,
            dayOfMonth: isEditableMode ? mapped.dayOfMonth : dayOfMonth,
            cron: isEditableMode ? mapped.cron : cron,
            timezone: isEditableMode ? nextTz : timezone,
            deepDrill: nextDeepDrill
        )
        let preserved = hasExistingTitle || hasExistingPrompt || (keepDeepDrill && deepDrill != mapped.deepDrill)
        return (merged, preserved)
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

    public func makeWriteSpec(
        paused: Bool?,
        omitScheduleFields: Bool = false,
        omitTimezone: Bool = false,
        omitDeepDrill: Bool = false
    ) -> RoutineWriteSpec {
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
            timezone: cleanTz,
            deepDrill: deepDrill,
            paused: paused,
            omitScheduleFields: omitScheduleFields,
            omitTimezone: omitTimezone,
            omitDeepDrill: omitDeepDrill
        )
    }

    public func makePreservingWriteSpec(
        for routine: BotRoutineSummary,
        paused: Bool?,
        omitDeepDrill: Bool = false
    ) -> RoutineWriteSpec {
        let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanPrompt = promptMd.trimmingCharacters(in: .whitespacesAndNewlines)
        let rawTz = routine.timezone?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return RoutineWriteSpec(
            title: cleanTitle.isEmpty ? String(cleanPrompt.prefix(48)) : cleanTitle,
            promptMd: cleanPrompt.isEmpty ? cleanTitle : cleanPrompt,
            scheduleMode: ScheduleDraftInput.normalizedMode(routine.scheduleMode, cron: routine.cron),
            timeOfDay: routine.timeOfDay,
            daysOfWeek: routine.daysOfWeek.isEmpty ? nil : routine.daysOfWeek,
            dayOfMonth: routine.dayOfMonth,
            cron: routine.cron,
            timezone: rawTz,
            deepDrill: deepDrill,
            paused: paused,
            omitScheduleFields: true,
            omitTimezone: true,
            omitDeepDrill: omitDeepDrill
        )
    }
}

public enum SchedulePreviewCalculator {
    public static let commonTimezones: [String] = [
        "Asia/Seoul",
        "Asia/Tokyo",
        "Asia/Singapore",
        "Asia/Shanghai",
        "Asia/Hong_Kong",
        "Australia/Sydney",
        "UTC",
        "America/Los_Angeles",
        "America/Denver",
        "America/Chicago",
        "America/New_York",
        "Europe/London",
        "Europe/Berlin",
        "Europe/Paris",
    ]

    private static let serverNamedOffsets: [String: Int] = [
        "asia/seoul": 540,
        "asia/tokyo": 540,
        "kst": 540,
        "jst": 540,
        "utc": 0,
        "etc/utc": 0,
        "gmt": 0,
        "europe/london": 0,
        "america/los_angeles": -480,
        "pst": -480,
        "america/denver": -420,
        "mst": -420,
        "america/chicago": -360,
        "cst": -360,
        "america/new_york": -300,
        "est": -300,
        "europe/berlin": 60,
        "europe/paris": 60,
        "cet": 60,
        "asia/shanghai": 480,
        "asia/singapore": 480,
        "asia/hong_kong": 480,
        "australia/sydney": 600,
    ]

    public static func parseUtcOffsetMinutes(_ raw: String) -> Int? {
        var stripped = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        for prefix in ["UTC", "utc", "GMT", "gmt"] {
            if stripped.hasPrefix(prefix) {
                stripped = String(stripped.dropFirst(prefix.count)).trimmingCharacters(in: .whitespacesAndNewlines)
                break
            }
        }
        guard !stripped.isEmpty else { return nil }
        let sign: Int
        let rest: String
        if stripped.hasPrefix("+") {
            sign = 1
            rest = String(stripped.dropFirst())
        } else if stripped.hasPrefix("-") {
            sign = -1
            rest = String(stripped.dropFirst())
        } else {
            return nil
        }
        let parts = rest.split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 1 || parts.count == 2,
              let hours = Int(parts[0]),
              let mins = parts.count == 2 ? Int(parts[1]) : 0,
              (0...14).contains(hours),
              (0...59).contains(mins) else {
            return nil
        }
        let total = sign * (hours * 60 + mins)
        return (-720...840).contains(total) ? total : nil
    }

    public static func serverOffsetMinutes(for raw: String?) -> Int? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if let named = serverNamedOffsets[trimmed.lowercased()] {
            return named
        }
        return parseUtcOffsetMinutes(trimmed)
    }

    public static func formatUtcOffset(_ offsetMinutes: Int) -> String {
        let clamped = max(-720, min(840, offsetMinutes))
        if clamped == 0 { return "UTC" }
        let sign = clamped >= 0 ? "+" : "-"
        let absVal = abs(clamped)
        return String(format: "UTC%@%02d:%02d", sign, absVal / 60, absVal % 60)
    }

    public static func serverSupportedTimezone(for timeZone: TimeZone) -> String {
        let id = timeZone.identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        if serverNamedOffsets[id.lowercased()] != nil {
            return id
        }
        return formatUtcOffset(timeZone.secondsFromGMT() / 60)
    }

    public static func normalizedTimezone(_ raw: String?, fallback: String) -> String {
        if let raw {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if serverOffsetMinutes(for: trimmed) != nil {
                return trimmed
            }
        }
        let fallbackTrimmed = fallback.trimmingCharacters(in: .whitespacesAndNewlines)
        if serverOffsetMinutes(for: fallbackTrimmed) != nil {
            return fallbackTrimmed
        }
        return serverSupportedTimezone(for: .current)
    }

    public static func selectableTimezones(including candidates: [String?]) -> [String] {
        var result: [String] = []
        for candidate in candidates + commonTimezones.map(Optional.some) {
            guard let raw = candidate?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !raw.isEmpty,
                  serverOffsetMinutes(for: raw) != nil,
                  !result.contains(raw) else {
                continue
            }
            result.append(raw)
        }
        return result.isEmpty ? ["Asia/Seoul", "UTC"] : result
    }

    public static func tzOffsetMinutes(for timezoneIdentifier: String, at date: Date = Date()) -> Int {
        if let fixed = serverOffsetMinutes(for: timezoneIdentifier) {
            return fixed
        }
        let tz = TimeZone(identifier: timezoneIdentifier.trimmingCharacters(in: .whitespacesAndNewlines))
            ?? .current
        return tz.secondsFromGMT(for: date) / 60
    }

    public static func parseCronFixedTime(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let fields = raw.trimmingCharacters(in: .whitespacesAndNewlines).split(whereSeparator: \.isWhitespace)
        guard fields.count == 5,
              let minute = Int(fields[0]),
              let hour = Int(fields[1]),
              (0...23).contains(hour),
              (0...59).contains(minute) else {
            return nil
        }
        return String(format: "%02d:%02d", hour, minute)
    }

    public static func parseCronFixedDayOfMonth(_ raw: String?) -> Int? {
        guard let raw else { return nil }
        let fields = raw.trimmingCharacters(in: .whitespacesAndNewlines).split(whereSeparator: \.isWhitespace)
        guard fields.count == 5,
              let dom = Int(fields[2]),
              (1...31).contains(dom) else {
            return nil
        }
        return dom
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
        let cleanMode = mode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if cleanMode == "off" || cleanMode == "first_chat" {
            return .failure(.nonRecurringMode(cleanMode))
        }
        if !ScheduleDraftInput.isEditableScheduleMode(cleanMode) {
            return .failure(.unsupportedPreviewMode(cleanMode))
        }
        if cleanMode == "custom" {
            let trimmed = customCron.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else {
                return .failure(.invalidCron("cron 식을 입력해 주세요."))
            }
            return parseCron(trimmed).map { _ in trimmed }
        }
        guard parseTimeOfDay(timeOfDay) != nil else {
            return .failure(.invalidTimeOfDay(timeOfDay))
        }
        if cleanMode == "weekly" {
            let valid = (daysOfWeek ?? []).filter { (0...6).contains($0) }
            guard !valid.isEmpty else {
                return .failure(.invalidDaysOfWeek)
            }
        }
        if cleanMode == "monthly" {
            let dom = dayOfMonth ?? 1
            guard (1...31).contains(dom) else {
                return .failure(.invalidDayOfMonth(dom))
            }
        }
        guard let expr = buildPresetCron(
            mode: cleanMode,
            timeOfDay: timeOfDay,
            daysOfWeek: daysOfWeek,
            dayOfMonth: dayOfMonth
        ) else {
            return .failure(.invalidCron("반복 일정을 해석할 수 없어요."))
        }
        return .success(expr)
    }

    public static func canSaveDraft(
        isEditing: Bool,
        isPreservingUnsupportedMode: Bool,
        scheduleChanged: Bool,
        timezoneChanged: Bool,
        previewResult: Result<[Date], SchedulePreviewError>
    ) -> Bool {
        if isEditing {
            if isPreservingUnsupportedMode {
                return true
            }
            if !scheduleChanged && !timezoneChanged {
                return true
            }
        }
        if case .success = previewResult {
            return true
        }
        return false
    }

    public static func nextRuns(
        for routine: BotRoutineSummary,
        fallbackTimezone: String = "Asia/Seoul",
        from: Date = Date(),
        count: Int = 3
    ) -> Result<[Date], SchedulePreviewError> {
        let mode = ScheduleDraftInput.normalizedMode(routine.scheduleMode, cron: routine.cron)
        if mode == "off" || mode == "first_chat" {
            return .failure(.nonRecurringMode(mode))
        }
        if mode == "interval" || !ScheduleDraftInput.isEditableScheduleMode(mode) {
            return .failure(.unsupportedPreviewMode(mode))
        }
        let rawTz = routine.timezone?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !rawTz.isEmpty && serverOffsetMinutes(for: rawTz) == nil {
            return .failure(.invalidTimezone(rawTz))
        }
        let resolvedTz = rawTz.isEmpty
            ? normalizedTimezone(fallbackTimezone, fallback: "Asia/Seoul")
            : rawTz
        let cleanCron = routine.cron?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if mode == "custom" {
            return nextRuns(
                mode: "custom",
                timeOfDay: "",
                daysOfWeek: nil,
                dayOfMonth: nil,
                customCron: cleanCron,
                timezone: resolvedTz,
                from: from,
                count: count
            )
        }
        if mode == "weekly" {
            let validDays = routine.daysOfWeek.filter { (0...6).contains($0) }
            if validDays.isEmpty {
                if !cleanCron.isEmpty {
                    return nextRuns(
                        mode: "custom",
                        timeOfDay: "",
                        daysOfWeek: nil,
                        dayOfMonth: nil,
                        customCron: cleanCron,
                        timezone: resolvedTz,
                        from: from,
                        count: count
                    )
                }
                let fallbackTime = routine.timeOfDay ?? parseCronFixedTime(cleanCron) ?? "09:00"
                return nextRuns(
                    mode: "weekly",
                    timeOfDay: fallbackTime,
                    daysOfWeek: [1, 2, 3, 4, 5],
                    dayOfMonth: nil,
                    customCron: "",
                    timezone: resolvedTz,
                    from: from,
                    count: count
                )
            }
        }
        let draft = ScheduleDraftInput.from(routine: routine, fallbackTimezone: resolvedTz)
        return nextRuns(
            mode: mode,
            timeOfDay: draft.timeOfDay,
            daysOfWeek: draft.effectiveDaysOfWeek(),
            dayOfMonth: draft.effectiveDayOfMonth(),
            customCron: draft.cron,
            timezone: resolvedTz,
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
        let cleanMode = mode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if cleanMode == "off" || cleanMode == "first_chat" {
            return .failure(.nonRecurringMode(cleanMode))
        }
        if !ScheduleDraftInput.isEditableScheduleMode(cleanMode) {
            return .failure(.unsupportedPreviewMode(cleanMode))
        }
        let cleanTz = timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let offsetMins = serverOffsetMinutes(for: cleanTz),
              let tz = TimeZone(secondsFromGMT: offsetMins * 60) else {
            return .failure(.invalidTimezone(timezone))
        }
        guard count > 0 else { return .success([]) }
        let exprResult = resolveCron(
            mode: cleanMode,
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
        let label = timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        let tz: TimeZone
        if let offsetMins = serverOffsetMinutes(for: label),
           let fixed = TimeZone(secondsFromGMT: offsetMins * 60) {
            tz = fixed
        } else {
            tz = .current
        }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = tz
        let parts = calendar.dateComponents([.year, .month, .day, .hour, .minute], from: date)
        let weekday = ScheduleCalendarWindow.weekdayLabel(of: date, calendar: calendar)
        let displayLabel = label.isEmpty ? tz.identifier : label
        return String(
            format: "%04d-%02d-%02d (%@) %02d:%02d %@",
            parts.year ?? 0,
            parts.month ?? 0,
            parts.day ?? 0,
            weekday,
            parts.hour ?? 0,
            parts.minute ?? 0,
            displayLabel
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

    private enum FieldKind {
        case minute
        case hour
        case dayOfMonth
        case month
        case dayOfWeek
    }

    private static func parseCron(_ raw: String) -> Result<ParsedCron, SchedulePreviewError> {
        let parts = raw.split(whereSeparator: \.isWhitespace).map(String.init)
        guard parts.count == 5 else {
            return .failure(.invalidCron("cron 식은 5개 항목(분 시 일 월 요일)으로 입력해 주세요."))
        }
        guard let minutes = parseField(parts[0], range: 0...59, kind: .minute),
              let hours = parseField(parts[1], range: 0...23, kind: .hour),
              let daysOfMonth = parseField(parts[2], range: 1...31, kind: .dayOfMonth),
              let months = parseField(parts[3], range: 1...12, kind: .month),
              let daysOfWeek = parseField(parts[4], range: 0...7, kind: .dayOfWeek) else {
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

    private static func parseToken(_ raw: String, kind: FieldKind) -> Int? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let upper = trimmed.uppercased()
        switch kind {
        case .month:
            switch upper {
            case "JAN": return 1
            case "FEB": return 2
            case "MAR": return 3
            case "APR": return 4
            case "MAY": return 5
            case "JUN": return 6
            case "JUL": return 7
            case "AUG": return 8
            case "SEP": return 9
            case "OCT": return 10
            case "NOV": return 11
            case "DEC": return 12
            default: return Int(trimmed)
            }
        case .dayOfWeek:
            switch upper {
            case "SUN", "SUNDAY", "일": return 0
            case "MON", "MONDAY", "월": return 1
            case "TUE", "TUESDAY", "화": return 2
            case "WED", "WEDNESDAY", "수": return 3
            case "THU", "THURSDAY", "목": return 4
            case "FRI", "FRIDAY", "금": return 5
            case "SAT", "SATURDAY", "토": return 6
            default: return Int(trimmed)
            }
        default:
            return Int(trimmed)
        }
    }

    private static func parseField(
        _ raw: String,
        range: ClosedRange<Int>,
        kind: FieldKind
    ) -> Set<Int>? {
        let isDayOfWeek = kind == .dayOfWeek
        var values: Set<Int> = []
        let items = raw.split(separator: ",", omittingEmptySubsequences: false)
        guard !items.isEmpty else { return nil }
        for itemSub in items {
            let item = String(itemSub).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !item.isEmpty else { return nil }
            let stepParts = item.split(separator: "/", omittingEmptySubsequences: false)
            guard stepParts.count == 1 || stepParts.count == 2 else { return nil }
            let step: Int
            if stepParts.count == 2 {
                guard let parsedStep = Int(stepParts[1].trimmingCharacters(in: .whitespacesAndNewlines)),
                      parsedStep >= 1 else {
                    return nil
                }
                step = parsedStep
            } else {
                step = 1
            }

            let base = String(stepParts[0]).trimmingCharacters(in: .whitespacesAndNewlines)
            let lower: Int
            let upper: Int
            if base == "*" {
                lower = range.lowerBound
                upper = range.upperBound
            } else if base.contains("-") {
                let bounds = base.split(separator: "-", omittingEmptySubsequences: false)
                guard bounds.count == 2,
                      let start = parseToken(String(bounds[0]), kind: kind),
                      let end = parseToken(String(bounds[1]), kind: kind),
                      range.contains(start),
                      range.contains(end),
                      start <= end else {
                    return nil
                }
                lower = start
                upper = end
            } else {
                guard let single = parseToken(base, kind: kind), range.contains(single) else { return nil }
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
