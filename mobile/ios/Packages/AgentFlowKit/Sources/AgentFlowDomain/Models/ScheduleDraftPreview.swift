import Foundation

public enum SchedulePreviewError: Error, Equatable, Sendable {
    case invalidTimezone(String)
    case invalidTimeOfDay(String)
    case invalidDayOfMonth(Int)
    case invalidDaysOfWeek
    case invalidInterval(String)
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
                return "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요."
            }
            return "알 수 없는 시간대(\(clean))입니다. 목록에서 지역을 선택해 주세요."
        case .invalidTimeOfDay:
            return "실행 시각은 HH:MM 형식(00:00~23:59)으로 입력해 주세요."
        case .invalidDayOfMonth:
            return "매월 실행일은 1일부터 31일 사이로 입력해 주세요."
        case .invalidDaysOfWeek:
            return "매주 실행할 요일을 1개 이상 선택해 주세요."
        case .invalidInterval(let reason):
            return reason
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

public struct SchedulePreviewRequest: Sendable, Equatable, Hashable {
    public let timezoneRule: String
    public let timezone: String
    public let scheduleMode: String
    public let timeOfDay: String?
    public let daysOfWeek: [String]?
    public let dayOfMonth: Int?
    public let intervalMinutes: Int?
    public let intervalHours: Int?
    public let cron: String?

    public init(
        timezoneRule: String = ScheduleDraftInput.timezoneRuleLocal,
        timezone: String,
        scheduleMode: String,
        timeOfDay: String? = nil,
        daysOfWeek: [String]? = nil,
        dayOfMonth: Int? = nil,
        intervalMinutes: Int? = nil,
        intervalHours: Int? = nil,
        cron: String? = nil
    ) {
        self.timezoneRule = timezoneRule
        self.timezone = timezone
        self.scheduleMode = scheduleMode
        self.timeOfDay = timeOfDay
        self.daysOfWeek = daysOfWeek
        self.dayOfMonth = dayOfMonth
        self.intervalMinutes = intervalMinutes
        self.intervalHours = intervalHours
        self.cron = cron
    }
}

public struct SchedulePreviewResponse: Sendable, Equatable {
    public let timezoneRule: String
    public let timezone: String
    public let nextRunsMs: [Int64]

    public init(timezoneRule: String, timezone: String, nextRunsMs: [Int64]) {
        self.timezoneRule = timezoneRule
        self.timezone = timezone
        self.nextRunsMs = nextRunsMs
    }

    public static func isStrictlyAscending(_ values: [Int64]) -> Bool {
        guard values.count <= 3 else { return false }
        if values.count < 2 { return true }
        for index in 1..<values.count where values[index] <= values[index - 1] {
            return false
        }
        return true
    }

    public func isValid(for expectedTimezone: String) -> Bool {
        timezoneRule == ScheduleDraftInput.timezoneRuleLocal
            && timezone == expectedTimezone
            && Self.isStrictlyAscending(nextRunsMs)
    }
}

public enum SchedulePreviewRequestPlan: Sendable, Equatable {
    case hidden
    case legacyKept
    case invalid(SchedulePreviewError)
    case request(SchedulePreviewRequest)
}

public enum SchedulePreviewState: Sendable, Equatable {
    case hidden
    case legacyKept
    case loading
    case loaded(timezone: String, nextRunsMs: [Int64])
    case invalidInput(String)
    case offline
    case unsupportedServer
    case forbidden(String)
    case failed(String)

    public var confirmedNextRunsMs: [Int64]? {
        if case .loaded(_, let runs) = self { return runs }
        return nil
    }

    public var blocksNewSave: Bool {
        switch self {
        case .invalidInput:
            return true
        default:
            return false
        }
    }

    public static func from(error: Error) -> SchedulePreviewState {
        if let domainError = error as? DomainError {
            switch domainError {
            case .transportFailure:
                return .offline
            case .unauthorized:
                return .forbidden("인증이 필요합니다. 기기를 다시 연결해 주세요.")
            case .serverRefused(let code, let message):
                let normalized = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                if normalized == "preview_unsupported"
                    || normalized == "not_supported"
                    || normalized == "http_404"
                    || normalized == "http_405"
                    || normalized == "http_501"
                    || normalized == "not_found"
                    || normalized == "method_not_allowed"
                    || normalized == "not_implemented" {
                    return .unsupportedServer
                }
                if normalized == "mobile_readonly"
                    || normalized == "mobile_scope_denied"
                    || normalized == "forbidden"
                    || normalized == "http_403" {
                    return .forbidden(UserFacingCopy.refusalMessageKo(code: code, fallback: message))
                }
                if normalized == "invalid_timezone"
                    || normalized == "invalid_cron"
                    || normalized == "invalid_input"
                    || normalized == "invalid_timezone_rule" {
                    return .invalidInput(UserFacingCopy.refusalMessageKo(code: code, fallback: message))
                }
                return .failed(UserFacingCopy.errorMessageKo(domainError))
            case .networkFailure(let raw):
                let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                if trimmed == "HTTP 404" || trimmed == "HTTP 405" || trimmed == "HTTP 501" {
                    return .unsupportedServer
                }
                if trimmed == "HTTP 403" {
                    return .forbidden(UserFacingCopy.refusalMessageKo(code: "http_403", fallback: ""))
                }
                return .failed(UserFacingCopy.errorMessageKo(domainError))
            default:
                return .failed(UserFacingCopy.errorMessageKo(domainError))
            }
        }
        return .failed(UserFacingCopy.errorMessageKo(error))
    }
}

public struct SchedulePreviewKey: Sendable, Equatable, Hashable {
    public let hostContextKey: String
    public let targetKey: String
    public let request: SchedulePreviewRequest

    public init(hostContextKey: String, targetKey: String, request: SchedulePreviewRequest) {
        self.hostContextKey = hostContextKey
        self.targetKey = targetKey
        self.request = request
    }
}

public struct SchedulePreviewCoordinator: Sendable {
    public private(set) var state: SchedulePreviewState = .hidden
    public private(set) var activeKey: SchedulePreviewKey?
    public private(set) var generation: UInt64 = 0
    private var completedKey: SchedulePreviewKey?

    public init() {}

    public mutating func reset() {
        generation &+= 1
        activeKey = nil
        completedKey = nil
        state = .hidden
    }

    public mutating func prepare(
        plan: SchedulePreviewRequestPlan,
        hostContextKey: String,
        targetKey: String,
        isOnline: Bool,
        canPreview: Bool,
        forbiddenReason: String?
    ) -> (key: SchedulePreviewKey, generation: UInt64)? {
        switch plan {
        case .hidden:
            generation &+= 1
            activeKey = nil
            completedKey = nil
            state = .hidden
            return nil
        case .legacyKept:
            generation &+= 1
            activeKey = nil
            completedKey = nil
            state = .legacyKept
            return nil
        case .invalid(let error):
            generation &+= 1
            activeKey = nil
            completedKey = nil
            state = .invalidInput(error.messageKo)
            return nil
        case .request(let request):
            if !isOnline {
                generation &+= 1
                activeKey = nil
                completedKey = nil
                state = .offline
                return nil
            }
            if !canPreview {
                generation &+= 1
                activeKey = nil
                completedKey = nil
                state = .forbidden(forbiddenReason ?? "보기 전용으로 연결된 기기에서는 다음 실행 미리보기를 사용할 수 없습니다.")
                return nil
            }
            let key = SchedulePreviewKey(hostContextKey: hostContextKey, targetKey: targetKey, request: request)
            if activeKey == key, state == .loading {
                return nil
            }
            if completedKey == key {
                switch state {
                case .loaded, .unsupportedServer, .forbidden:
                    return nil
                default:
                    break
                }
            }
            generation &+= 1
            activeKey = key
            completedKey = nil
            state = .loading
            return (key, generation)
        }
    }

    public mutating func cancel(key: SchedulePreviewKey, generation: UInt64) {
        guard self.generation == generation, self.activeKey == key, state == .loading else { return }
        self.generation &+= 1
        activeKey = nil
        completedKey = nil
        state = .hidden
    }

    public mutating func completeSuccess(
        response: SchedulePreviewResponse,
        key: SchedulePreviewKey,
        generation: UInt64
    ) -> Bool {
        guard self.generation == generation, self.activeKey == key else { return false }
        completedKey = key
        guard response.isValid(for: key.request.timezone) else {
            state = .failed("서버의 다음 실행 미리보기 응답 형식이 올바르지 않습니다.")
            return true
        }
        state = .loaded(timezone: response.timezone, nextRunsMs: response.nextRunsMs)
        return true
    }

    public mutating func completeFailure(
        error: Error,
        key: SchedulePreviewKey,
        generation: UInt64
    ) -> Bool {
        guard self.generation == generation, self.activeKey == key else { return false }
        completedKey = key
        state = SchedulePreviewState.from(error: error)
        return true
    }
}

public struct ScheduleDraftInput: Sendable, Equatable {
    public static let timezoneRuleLocal = "local"
    public static let timezoneRuleLegacy = "legacy"

    public static let editableScheduleModes: [String] = [
        "daily",
        "weekdays",
        "weekly",
        "monthly",
        "custom",
    ]

    public static let localEditableScheduleModes: [String] = [
        "daily",
        "weekdays",
        "weekly",
        "monthly",
        "interval",
        "custom",
    ]

    public var title: String
    public var botId: String
    public var promptMd: String
    public var scheduleMode: String
    public var timeOfDay: String
    public var daysOfWeek: Set<Int>
    public var dayOfMonth: Int
    public var intervalValue: Int
    public var intervalUnit: String
    public var cron: String
    public var timezone: String
    public var timezoneRule: String
    public var deepDrill: Bool

    public init(
        title: String = "",
        botId: String = "",
        promptMd: String = "",
        scheduleMode: String = "daily",
        timeOfDay: String = "09:00",
        daysOfWeek: Set<Int> = [1],
        dayOfMonth: Int = 1,
        intervalValue: Int = 30,
        intervalUnit: String = "minutes",
        cron: String = "",
        timezone: String = "Asia/Seoul",
        timezoneRule: String = ScheduleDraftInput.timezoneRuleLocal,
        deepDrill: Bool = false
    ) {
        self.title = title
        self.botId = botId
        self.promptMd = promptMd
        self.scheduleMode = scheduleMode
        self.timeOfDay = timeOfDay
        self.daysOfWeek = daysOfWeek
        self.dayOfMonth = dayOfMonth
        self.intervalValue = intervalValue
        self.intervalUnit = intervalUnit
        self.cron = cron
        self.timezone = timezone
        self.timezoneRule = timezoneRule
        self.deepDrill = deepDrill
    }

    public var isLocalTimezoneRule: Bool {
        timezoneRule.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == Self.timezoneRuleLocal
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

    public static func isLocalEditableScheduleMode(_ mode: String) -> Bool {
        localEditableScheduleModes.contains(mode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())
    }

    public var isEditableMode: Bool {
        isLocalTimezoneRule ? Self.isLocalEditableScheduleMode(scheduleMode) : Self.isEditableScheduleMode(scheduleMode)
    }

    public static func from(
        draft: ParsedScheduleDraft,
        botId: String,
        fallbackTimezone: String,
        deepDrillOverride: Bool? = nil
    ) -> ScheduleDraftInput {
        let validDays = Set(draft.daysOfWeek.filter { (0...6).contains($0) })
        let resolvedTz = SchedulePreviewCalculator.canonicalTimezone(draft.timezone)
            ?? SchedulePreviewCalculator.canonicalTimezone(fallbackTimezone)
            ?? SchedulePreviewCalculator.deviceLocalTimezone(for: .current)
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
            timezoneRule: Self.timezoneRuleLocal,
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
        let resolvedIntervalUnit: String
        let resolvedIntervalValue: Int
        if let hours = routine.intervalHours, (1...24).contains(hours) {
            resolvedIntervalUnit = "hours"
            resolvedIntervalValue = hours
        } else if let minutes = routine.intervalMinutes, (1...1440).contains(minutes) {
            resolvedIntervalUnit = "minutes"
            resolvedIntervalValue = minutes
        } else {
            resolvedIntervalUnit = "minutes"
            resolvedIntervalValue = 30
        }
        return ScheduleDraftInput(
            title: routine.title ?? "",
            botId: routine.botId,
            promptMd: routine.promptMd ?? "",
            scheduleMode: resolvedMode,
            timeOfDay: resolvedTime,
            daysOfWeek: resolvedDays,
            dayOfMonth: resolvedDom,
            intervalValue: resolvedIntervalValue,
            intervalUnit: resolvedIntervalUnit,
            cron: cleanCron,
            timezone: resolvedTz,
            timezoneRule: routine.effectiveTimezoneRule,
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
        let canonicalCurrent = SchedulePreviewCalculator.canonicalTimezone(timezone)
        let canonicalParsed = SchedulePreviewCalculator.canonicalTimezone(rawParsedTz)
        let nextTz: String
        if rawParsedTz.isEmpty {
            nextTz = timezone
        } else if let canonicalCurrent,
                  let canonicalParsed,
                  SchedulePreviewCalculator.serverOffsetMinutes(for: canonicalCurrent) != nil,
                  SchedulePreviewCalculator.serverOffsetMinutes(for: canonicalParsed) != nil,
                  SchedulePreviewCalculator.serverOffsetMinutes(for: canonicalCurrent) == SchedulePreviewCalculator.serverOffsetMinutes(for: canonicalParsed) {
            nextTz = timezone
        } else if !isLocalTimezoneRule {
            nextTz = mapped.timezone
        } else if preserveExistingContent && canonicalCurrent != nil {
            nextTz = timezone
        } else {
            nextTz = canonicalParsed ?? mapped.timezone
        }
        let merged = ScheduleDraftInput(
            title: nextTitle,
            botId: botId,
            promptMd: nextPrompt,
            scheduleMode: isEditableMode ? mapped.scheduleMode : scheduleMode,
            timeOfDay: isEditableMode ? mapped.timeOfDay : timeOfDay,
            daysOfWeek: isEditableMode ? mapped.daysOfWeek : daysOfWeek,
            dayOfMonth: isEditableMode ? mapped.dayOfMonth : dayOfMonth,
            intervalValue: isEditableMode ? mapped.intervalValue : intervalValue,
            intervalUnit: isEditableMode ? mapped.intervalUnit : intervalUnit,
            cron: isEditableMode ? mapped.cron : cron,
            timezone: isEditableMode ? nextTz : timezone,
            timezoneRule: timezoneRule,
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

    public func effectiveIntervalMinutes() -> Int? {
        guard scheduleMode == "interval", intervalUnit != "hours" else { return nil }
        return (1...1440).contains(intervalValue) ? intervalValue : nil
    }

    public func effectiveIntervalHours() -> Int? {
        guard scheduleMode == "interval", intervalUnit == "hours" else { return nil }
        return (1...24).contains(intervalValue) ? intervalValue : nil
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

    public func buildPreviewRequest() -> SchedulePreviewRequestPlan {
        let mode = scheduleMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if mode == "off" || mode == "first_chat" {
            return .hidden
        }
        if !isLocalTimezoneRule {
            return .legacyKept
        }
        guard let canonicalTz = SchedulePreviewCalculator.canonicalTimezone(timezone) else {
            return .invalid(.invalidTimezone(timezone))
        }
        switch mode {
        case "daily", "weekdays":
            guard let (hour, minute) = SchedulePreviewCalculator.parseTimeOfDay(timeOfDay) else {
                return .invalid(.invalidTimeOfDay(timeOfDay))
            }
            return .request(SchedulePreviewRequest(
                timezoneRule: Self.timezoneRuleLocal,
                timezone: canonicalTz,
                scheduleMode: mode,
                timeOfDay: String(format: "%02d:%02d", hour, minute)
            ))
        case "weekly":
            guard let (hour, minute) = SchedulePreviewCalculator.parseTimeOfDay(timeOfDay) else {
                return .invalid(.invalidTimeOfDay(timeOfDay))
            }
            let days = daysOfWeek.filter { (0...6).contains($0) }.sorted()
            guard !days.isEmpty else {
                return .invalid(.invalidDaysOfWeek)
            }
            return .request(SchedulePreviewRequest(
                timezoneRule: Self.timezoneRuleLocal,
                timezone: canonicalTz,
                scheduleMode: "weekly",
                timeOfDay: String(format: "%02d:%02d", hour, minute),
                daysOfWeek: days.map(String.init)
            ))
        case "monthly":
            guard let (hour, minute) = SchedulePreviewCalculator.parseTimeOfDay(timeOfDay) else {
                return .invalid(.invalidTimeOfDay(timeOfDay))
            }
            guard (1...31).contains(dayOfMonth) else {
                return .invalid(.invalidDayOfMonth(dayOfMonth))
            }
            return .request(SchedulePreviewRequest(
                timezoneRule: Self.timezoneRuleLocal,
                timezone: canonicalTz,
                scheduleMode: "monthly",
                timeOfDay: String(format: "%02d:%02d", hour, minute),
                dayOfMonth: dayOfMonth
            ))
        case "interval":
            if intervalUnit == "hours" {
                guard (1...24).contains(intervalValue) else {
                    return .invalid(.invalidInterval("시간 간격은 1에서 24 사이로 입력해 주세요."))
                }
                return .request(SchedulePreviewRequest(
                    timezoneRule: Self.timezoneRuleLocal,
                    timezone: canonicalTz,
                    scheduleMode: "interval",
                    intervalHours: intervalValue
                ))
            }
            guard (1...1440).contains(intervalValue) else {
                return .invalid(.invalidInterval("분 간격은 1에서 1440 사이로 입력해 주세요."))
            }
            return .request(SchedulePreviewRequest(
                timezoneRule: Self.timezoneRuleLocal,
                timezone: canonicalTz,
                scheduleMode: "interval",
                intervalMinutes: intervalValue
            ))
        case "custom":
            let trimmed = cron.trimmingCharacters(in: .whitespacesAndNewlines)
            let fields = trimmed.split(whereSeparator: \.isWhitespace)
            guard fields.count == 5 else {
                return .invalid(.invalidCron("표현식을 확인해 주세요"))
            }
            return .request(SchedulePreviewRequest(
                timezoneRule: Self.timezoneRuleLocal,
                timezone: canonicalTz,
                scheduleMode: "custom",
                cron: trimmed
            ))
        default:
            return .invalid(.unsupportedPreviewMode(mode))
        }
    }

    public func makeWriteSpec(
        paused: Bool?,
        omitScheduleFields: Bool = false,
        omitTimezone: Bool = false,
        omitTimezoneRule: Bool = true,
        omitDeepDrill: Bool = false
    ) -> RoutineWriteSpec {
        let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanPrompt = promptMd.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanTime = timeOfDay.trimmingCharacters(in: .whitespacesAndNewlines)
        let formattedTime = SchedulePreviewCalculator.parseTimeOfDay(cleanTime).map {
            String(format: "%02d:%02d", $0.hour, $0.minute)
        } ?? cleanTime
        let cleanTz = isLocalTimezoneRule
            ? (SchedulePreviewCalculator.canonicalTimezone(timezone) ?? timezone.trimmingCharacters(in: .whitespacesAndNewlines))
            : timezone.trimmingCharacters(in: .whitespacesAndNewlines)
        let mode = scheduleMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isInterval = mode == "interval"
        let resolvedRule: String? = omitTimezoneRule ? nil : (isLocalTimezoneRule ? Self.timezoneRuleLocal : Self.timezoneRuleLegacy)
        return RoutineWriteSpec(
            title: cleanTitle.isEmpty ? String(cleanPrompt.prefix(48)) : cleanTitle,
            promptMd: cleanPrompt.isEmpty ? cleanTitle : cleanPrompt,
            scheduleMode: mode,
            timeOfDay: (mode == "custom" || isInterval) ? nil : formattedTime,
            daysOfWeek: isInterval ? nil : effectiveDaysOfWeek(),
            dayOfMonth: isInterval ? nil : effectiveDayOfMonth(),
            intervalMinutes: effectiveIntervalMinutes(),
            intervalHours: effectiveIntervalHours(),
            cron: isInterval ? nil : effectiveCron(),
            timezone: cleanTz,
            timezoneRule: resolvedRule,
            deepDrill: deepDrill,
            paused: paused,
            omitScheduleFields: omitScheduleFields,
            omitTimezone: omitTimezone,
            omitTimezoneRule: omitTimezoneRule,
            omitDeepDrill: omitDeepDrill
        )
    }

    public func makePreservingWriteSpec(
        for routine: BotRoutineSummary,
        paused: Bool?,
        omitTimezoneRule: Bool = true,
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
            intervalMinutes: routine.intervalMinutes,
            intervalHours: routine.intervalHours,
            cron: routine.cron,
            timezone: rawTz,
            timezoneRule: omitTimezoneRule ? nil : timezoneRule,
            deepDrill: deepDrill,
            paused: paused,
            omitScheduleFields: true,
            omitTimezone: true,
            omitTimezoneRule: omitTimezoneRule,
            omitDeepDrill: omitDeepDrill
        )
    }
}

public enum SchedulePreviewCalculator {
    public static let featuredTimezones: [(id: String, label: String)] = [
        ("Asia/Seoul", "한국 시간(서울)"),
        ("UTC", "UTC"),
        ("America/New_York", "미국 동부(뉴욕)"),
        ("Europe/London", "영국(런던)"),
        ("Asia/Kolkata", "인도(콜카타)"),
    ]

    private static let timezoneAliases: [String: String] = [
        "asia/calcutta": "Asia/Kolkata",
        "asia/saigon": "Asia/Ho_Chi_Minh",
        "asia/katmandu": "Asia/Kathmandu",
        "europe/kiev": "Europe/Kyiv",
    ]

    private static func isFixedOffsetTimezoneIdentifier(_ raw: String) -> Bool {
        let upper = raw.uppercased()
        return upper.hasPrefix("UTC+")
            || upper.hasPrefix("UTC-")
            || upper.hasPrefix("GMT+")
            || upper.hasPrefix("GMT-")
            || upper.hasPrefix("+")
            || upper.hasPrefix("-")
    }

    public static func canonicalTimezone(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let normalized = timezoneAliases[trimmed.lowercased()] ?? trimmed
        if normalized.caseInsensitiveCompare("UTC") == .orderedSame
            || normalized.caseInsensitiveCompare("Etc/UTC") == .orderedSame
            || normalized.caseInsensitiveCompare("GMT") == .orderedSame {
            return "UTC"
        }
        if isFixedOffsetTimezoneIdentifier(normalized) {
            return nil
        }
        if let tz = TimeZone(identifier: normalized) {
            let resolved = tz.identifier
            if isFixedOffsetTimezoneIdentifier(resolved) {
                return nil
            }
            return timezoneAliases[resolved.lowercased()] ?? resolved
        }
        return nil
    }

    public static func deviceLocalTimezone(for timeZone: TimeZone = .current) -> String {
        canonicalTimezone(timeZone.identifier) ?? "UTC"
    }

    public static func timezoneDisplayLabel(for raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "미지정" }
        let canonical = canonicalTimezone(trimmed) ?? trimmed
        if let match = featuredTimezones.first(where: { $0.id == canonical }) {
            return match.label
        }
        return canonical
    }

    public static func observesDST(timezone raw: String, referenceDate: Date = Date()) -> Bool {
        guard let canonical = canonicalTimezone(raw),
              let tz = TimeZone(identifier: canonical) else {
            return false
        }
        guard let first = tz.nextDaylightSavingTimeTransition(after: referenceDate) else {
            return false
        }
        let yearAhead = referenceDate.addingTimeInterval(370 * 86_400)
        return first <= yearAhead
    }

    public static func localSelectableTimezones(including candidates: [String?]) -> [String] {
        var result: [String] = []
        for entry in featuredTimezones {
            if !result.contains(entry.id) {
                result.append(entry.id)
            }
        }
        for candidate in candidates + commonTimezones.map(Optional.some) {
            guard let canonical = canonicalTimezone(candidate), !result.contains(canonical) else {
                continue
            }
            result.append(canonical)
        }
        return result
    }

    public static func formatServerRunMs(_ epochMs: Int64, timezone: String) -> String {
        let date = Date(timeIntervalSince1970: Double(epochMs) / 1000.0)
        let canonical = canonicalTimezone(timezone) ?? timezone
        let tz = TimeZone(identifier: canonical) ?? TimeZone(secondsFromGMT: 0)!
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
            canonical
        )
    }

    public static func formatUtcIsoShort(_ epochMs: Int64) -> String {
        let date = Date(timeIntervalSince1970: Double(epochMs) / 1000.0)
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(secondsFromGMT: 0)!
        let parts = utc.dateComponents([.year, .month, .day, .hour, .minute], from: date)
        return String(
            format: "%04d-%02d-%02d %02d:%02d UTC",
            parts.year ?? 0,
            parts.month ?? 0,
            parts.day ?? 0,
            parts.hour ?? 0,
            parts.minute ?? 0
        )
    }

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
