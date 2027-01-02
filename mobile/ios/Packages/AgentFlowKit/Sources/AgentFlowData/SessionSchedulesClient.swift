import AgentFlowAGUI
import AgentFlowDomain
import Foundation

private enum SessionScheduleTimingParser {
    private static let weekdayLabels = ["일", "월", "화", "수", "목", "금", "토"]
    private static let weekdayOrder = [1, 2, 3, 4, 5, 6, 0]

    static func intValue(_ value: JsonValue?) -> Int? {
        switch value {
        case .int(let n):
            return Int(n)
        case .double(let d):
            return Int(d)
        case .string(let s):
            return Int(s.trimmingCharacters(in: .whitespacesAndNewlines))
        default:
            return nil
        }
    }

    static func weekdayIndex(from token: String) -> Int? {
        let normalized = token.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let n = Int(normalized) {
            if n == 7 { return 0 }
            if (0...6).contains(n) { return n }
            return nil
        }
        switch normalized {
        case "sun", "sunday", "일", "일요일": return 0
        case "mon", "monday", "월", "월요일": return 1
        case "tue", "tues", "tuesday", "화", "화요일": return 2
        case "wed", "wednesday", "수", "수요일": return 3
        case "thu", "thur", "thurs", "thursday", "목", "목요일": return 4
        case "fri", "friday", "금", "금요일": return 5
        case "sat", "saturday", "토", "토요일": return 6
        default: return nil
        }
    }

    static func parseDaysOfWeek(_ raw: JsonValue?) -> [Int] {
        guard let values = raw?.arrayValue else { return [] }
        var seen = Set<Int>()
        for entry in values {
            switch entry {
            case .int(let n):
                if let idx = weekdayIndex(from: String(n)) { seen.insert(idx) }
            case .double(let d):
                if let idx = weekdayIndex(from: String(Int(d))) { seen.insert(idx) }
            case .string(let s):
                if let idx = weekdayIndex(from: s) { seen.insert(idx) }
            default:
                continue
            }
        }
        return weekdayOrder.filter { seen.contains($0) }
    }

    static func formatWeekdays(_ days: [Int], timeOfDay: String?) -> String {
        let suffix = timeOfDay.flatMap { $0.isEmpty ? nil : " \($0)" } ?? ""
        let daySet = Set(days)
        if daySet.isEmpty {
            return "매주\(suffix)"
        }
        if daySet == Set([0, 1, 2, 3, 4, 5, 6]) {
            return "매일\(suffix)"
        }
        if daySet == Set([1, 2, 3, 4, 5]) {
            return "평일\(suffix)"
        }
        if daySet == Set([0, 6]) {
            return "주말\(suffix)"
        }
        let ordered = weekdayOrder.filter { daySet.contains($0) }
        let joined = ordered.map { weekdayLabels[$0] }.joined(separator: "·")
        return "매주 \(joined)\(suffix)"
    }

    static func parseCronWeekdayField(_ field: String) -> [Int]? {
        var seen = Set<Int>()
        for part in field.split(separator: ",") {
            let trimmed = String(part).trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.contains("-") {
                let bounds = trimmed.split(separator: "-", maxSplits: 1).map(String.init)
                guard bounds.count == 2,
                      let start = weekdayIndex(from: bounds[0]),
                      let end = weekdayIndex(from: bounds[1]) else {
                    return nil
                }
                if start <= end {
                    for idx in start...end { seen.insert(idx) }
                } else {
                    for idx in start...6 { seen.insert(idx) }
                    for idx in 0...end { seen.insert(idx) }
                }
            } else if let idx = weekdayIndex(from: trimmed) {
                seen.insert(idx)
            } else {
                return nil
            }
        }
        return seen.isEmpty ? nil : weekdayOrder.filter { seen.contains($0) }
    }

    static func parseIntListField(_ field: String, range: ClosedRange<Int>) -> [Int]? {
        var values: [Int] = []
        for part in field.split(separator: ",") {
            guard let n = Int(part.trimmingCharacters(in: .whitespacesAndNewlines)),
                  range.contains(n) else {
                return nil
            }
            if !values.contains(n) {
                values.append(n)
            }
        }
        return values.isEmpty ? nil : values.sorted()
    }

    static func describeCron(_ rawCron: String) -> String {
        let fields = rawCron.split(whereSeparator: \.isWhitespace).map(String.init)
        guard fields.count == 5 else { return "사용자 지정 반복" }
        let minuteField = fields[0]
        let hourField = fields[1]
        let domField = fields[2]
        let monthField = fields[3]
        let dowField = fields[4]

        if minuteField.hasPrefix("*/"),
           let step = Int(minuteField.dropFirst(2)), step > 0, step < 60, 60 % step == 0,
           hourField == "*", domField == "*", monthField == "*" {
            if dowField == "*" {
                return "\(step)분마다"
            }
            if let days = parseCronWeekdayField(dowField) {
                return "\(formatWeekdays(days, timeOfDay: nil)) \(step)분마다"
            }
        }

        if let minute = Int(minuteField), (0...59).contains(minute),
           hourField.hasPrefix("*/"),
           let step = Int(hourField.dropFirst(2)), step > 0, step < 24, 24 % step == 0,
           domField == "*", monthField == "*" {
            let intervalText = step == 1 ? "매시간" : "\(step)시간마다"
            if dowField == "*" {
                return minute == 0 ? intervalText : "\(intervalText) \(minute)분"
            }
            if let days = parseCronWeekdayField(dowField) {
                let minuteSuffix = minute == 0 ? "" : " \(minute)분"
                return "\(formatWeekdays(days, timeOfDay: nil)) \(intervalText)\(minuteSuffix)"
            }
        }

        if let minute = Int(minuteField), (0...59).contains(minute),
           hourField == "*", domField == "*", monthField == "*", dowField == "*" {
            return minute == 0 ? "매시간" : "매시간 \(minute)분"
        }

        if let minute = Int(minuteField), (0...59).contains(minute),
           let hour = Int(hourField), (0...23).contains(hour) {
            let clock = String(format: "%02d:%02d", hour, minute)
            if domField == "*" && monthField == "*" && dowField == "*" {
                return "매일 \(clock)"
            }
            if domField == "*" && monthField == "*" && dowField != "*",
               let days = parseCronWeekdayField(dowField) {
                return formatWeekdays(days, timeOfDay: clock)
            }
            if domField != "*" && monthField == "*" && dowField == "*",
               let days = parseIntListField(domField, range: 1...31) {
                let dayList = days.map { "\($0)일" }.joined(separator: "·")
                return "매월 \(dayList) \(clock)"
            }
            if domField != "*" && monthField != "*" && dowField == "*",
               let months = parseIntListField(monthField, range: 1...12),
               let days = parseIntListField(domField, range: 1...31),
               months.count == 1, days.count == 1 {
                return "매년 \(months[0])월 \(days[0])일 \(clock)"
            }
        }

        return "사용자 지정 반복"
    }

    static func parse(_ raw: JsonValue?) -> SessionScheduleTiming? {
        guard let object = raw?.objectValue else { return nil }
        let timezone = object["timezone"]?.stringValue
        let mode = (object["scheduleMode"]?.stringValue ?? object["mode"]?.stringValue ?? object["kind"]?.stringValue ?? "").lowercased()
        let timeOfDay = object["timeOfDay"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        let intervalHours = intValue(object["intervalHours"])
        let intervalMinutes = intValue(object["intervalMinutes"])
        let dayOfMonth = intValue(object["dayOfMonth"])
        let daysOfWeek = parseDaysOfWeek(object["daysOfWeek"])
        let cron = object["cron"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)

        let summary: String
        if let intervalHours, intervalHours == 1 {
            summary = "매시간"
        } else if let intervalHours, intervalHours > 1 {
            summary = "\(intervalHours)시간마다"
        } else if let intervalMinutes, intervalMinutes > 0 {
            if intervalMinutes >= 60 && intervalMinutes % 60 == 0 {
                let hours = intervalMinutes / 60
                summary = hours == 1 ? "매시간" : "\(hours)시간마다"
            } else {
                summary = "\(intervalMinutes)분마다"
            }
        } else if mode == "daily" || mode == "everyday" {
            summary = timeOfDay.flatMap { $0.isEmpty ? nil : "매일 \($0)" } ?? "매일"
        } else if mode == "weekdays" {
            summary = timeOfDay.flatMap { $0.isEmpty ? nil : "평일 \($0)" } ?? "평일"
        } else if mode == "weekly" {
            summary = formatWeekdays(daysOfWeek, timeOfDay: timeOfDay)
        } else if mode == "monthly" {
            let suffix = timeOfDay.flatMap { $0.isEmpty ? nil : " \($0)" } ?? ""
            if let dayOfMonth, (1...31).contains(dayOfMonth) {
                summary = "매월 \(dayOfMonth)일\(suffix)"
            } else {
                summary = "매월\(suffix)"
            }
        } else if mode == "custom" {
            if let cron, !cron.isEmpty {
                summary = describeCron(cron)
            } else {
                summary = "사용자 지정 반복"
            }
        } else if let cron, !cron.isEmpty {
            summary = describeCron(cron)
        } else if let timeOfDay, !timeOfDay.isEmpty {
            summary = timeOfDay
        } else {
            summary = "반복 예약"
        }
        return SessionScheduleTiming(timezone: timezone, summaryKo: summary)
    }
}

private struct SessionSchedulesResponseDTO: Decodable {
    struct AccessDTO: Decodable {
        let canManage: Bool?
        let reason: String?
    }

    struct RunDTO: Decodable {
        let id: String
        let status: String?
        let decision: String?
        let reason: String?
        let createdAtMs: Int64?

        var domain: SessionScheduleRunInfo {
            SessionScheduleRunInfo(
                id: id,
                status: status ?? decision ?? "unknown",
                decision: decision,
                reason: reason,
                createdAtMs: createdAtMs ?? 0
            )
        }
    }

    struct DraftDTO: Decodable {
        let id: String
        let sessionId: String?
        let revision: String?
        let state: String?
        let title: String?
        let promptMd: String?
        let schedule: JsonValue?
        let nextRunsMs: [Int64]?
        let autonomy: String?
        let questions: [SessionScheduleQuestion]?

        func domain(fallbackSessionId: String) -> SessionScheduleDraft {
            SessionScheduleDraft(
                id: id,
                sessionId: sessionId ?? fallbackSessionId,
                revision: revision ?? "",
                state: state ?? "needs_input",
                title: title ?? "예약",
                promptMd: promptMd ?? "",
                timing: SessionScheduleTimingParser.parse(schedule),
                nextRunsMs: nextRunsMs ?? [],
                autonomy: autonomy,
                questions: questions ?? []
            )
        }
    }

    struct ScheduleDTO: Decodable {
        let id: String
        let sessionId: String?
        let revision: String?
        let state: String?
        let pauseReason: String?
        let title: String?
        let promptMd: String?
        let schedule: JsonValue?
        let autonomy: String?
        let nextRunsMs: [Int64]?
        let lastRun: RunDTO?
        let activeRun: RunDTO?
        let allowedActions: [String]?

        func domain(fallbackSessionId: String) -> SessionScheduleItem {
            SessionScheduleItem(
                id: id,
                sessionId: sessionId ?? fallbackSessionId,
                revision: revision ?? "",
                state: state ?? "paused",
                pauseReason: pauseReason,
                title: title ?? "예약",
                promptMd: promptMd ?? "",
                timing: SessionScheduleTimingParser.parse(schedule),
                autonomy: autonomy,
                nextRunsMs: nextRunsMs ?? [],
                lastRun: lastRun?.domain,
                activeRun: activeRun?.domain,
                allowedActions: Set(allowedActions ?? [])
            )
        }
    }

    let sessionId: String?
    let revision: String?
    let automationsEnabled: Bool?
    let access: AccessDTO?
    let drafts: [DraftDTO]?
    let schedules: [ScheduleDTO]?

    func domain(fallbackSessionId: String) -> SessionSchedulesSnapshot {
        let resolvedSid = sessionId ?? fallbackSessionId
        return SessionSchedulesSnapshot(
            sessionId: resolvedSid,
            revision: revision ?? "",
            automationsEnabled: automationsEnabled ?? true,
            canManage: access?.canManage ?? false,
            accessReason: access?.reason,
            drafts: (drafts ?? []).map { $0.domain(fallbackSessionId: resolvedSid) },
            schedules: (schedules ?? []).map { $0.domain(fallbackSessionId: resolvedSid) },
            isSupported: true
        )
    }
}

private struct SessionScheduleActionBody: Encodable, Sendable {
    let requestId: String
    let expectedRevision: String
}

private struct SessionScheduleConfirmDraftBody: Encodable, Sendable {
    let requestId: String
    let expectedRevision: String
    let confirmedNextRunsMs: [Int64]
    let confirmedAutonomy: String
}

private struct SessionScheduleMutationAck: Decodable, Sendable {
    let idempotentReplay: Bool?
}

private struct SessionScheduleRunAckDTO: Decodable, Sendable {
    let idempotentReplay: Bool?
    let run: SessionSchedulesResponseDTO.RunDTO?
    let decision: String?
    let status: String?
    let reason: String?

    var domain: SessionScheduleRunResult {
        if let run {
            return SessionScheduleRunResult(
                idempotentReplay: idempotentReplay ?? false,
                run: run.domain
            )
        }
        if decision != nil || status != nil || reason != nil {
            return SessionScheduleRunResult(
                idempotentReplay: idempotentReplay ?? false,
                run: SessionScheduleRunInfo(
                    id: "",
                    status: status ?? decision ?? "unknown",
                    decision: decision,
                    reason: reason,
                    createdAtMs: 0
                )
            )
        }
        return SessionScheduleRunResult(
            idempotentReplay: idempotentReplay ?? false,
            run: nil
        )
    }
}

extension WorkspaceClient {
    private static func makeScheduleRequestId() -> String {
        "ios-\(UUID().uuidString.lowercased())"
    }

    package func fetchSessionSchedules(sessionId: String) async throws -> SessionSchedulesSnapshot {
        try await execute { context in
            let encodedId = try segment(sessionId)
            let (data, response) = try await api.getData(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/schedules",
                bearerToken: context.token,
                accept: "application/json",
                cachePolicy: .reloadIgnoringLocalCacheData,
                passthroughStatuses: [404, 405, 501]
            )
            if [405, 501].contains(response.statusCode) {
                return .empty(sessionId: sessionId, isSupported: false)
            }
            if response.statusCode == 404 {
                let envelope = try? JSONDecoder().decode(ApiErrorEnvelope.self, from: data)
                let code = envelope?.error?.code?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                    .lowercased()
                let cleanCode = (code?.isEmpty == false) ? code : nil
                if cleanCode == nil
                    || cleanCode == "route_not_found"
                    || cleanCode == "endpoint_not_found"
                    || cleanCode == "unsupported_capability" {
                    return .empty(sessionId: sessionId, isSupported: false)
                }
                let message = envelope?.error?.message?.trimmingCharacters(in: .whitespacesAndNewlines)
                throw DomainError.serverRefused(
                    code: cleanCode ?? "session_not_found",
                    message: (message?.isEmpty == false) ? message! : "대화를 찾을 수 없어요."
                )
            }
            guard !data.isEmpty else {
                return .empty(sessionId: sessionId)
            }
            let dto = try JSONDecoder().decode(SessionSchedulesResponseDTO.self, from: data)
            return dto.domain(fallbackSessionId: sessionId)
        }
    }

    package func confirmSessionScheduleDraft(
        sessionId: String,
        draft: SessionScheduleDraft
    ) async throws {
        guard draft.nextRunsMs.count == SessionScheduleDraft.requiredPreviewRunCount else {
            throw DomainError.invalidInput("다음 실행 3회를 모두 확인한 뒤 켤 수 있어요.")
        }
        guard let autonomy = draft.autonomy, !autonomy.isEmpty else {
            throw DomainError.invalidInput("권한 정보를 확인할 수 없어요.")
        }
        try await execute { context in
            let encodedSid = try segment(sessionId)
            let encodedDraftId = try segment(draft.id)
            let _: SessionScheduleMutationAck = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSid)/schedule-drafts/\(encodedDraftId)/confirm",
                body: SessionScheduleConfirmDraftBody(
                    requestId: Self.makeScheduleRequestId(),
                    expectedRevision: draft.revision,
                    confirmedNextRunsMs: draft.nextRunsMs,
                    confirmedAutonomy: autonomy
                ),
                bearerToken: context.token
            )
        }
    }

    package func cancelSessionScheduleDraft(
        sessionId: String,
        draftId: String,
        expectedRevision: String
    ) async throws {
        try await execute { context in
            let encodedSid = try segment(sessionId)
            let encodedDraftId = try segment(draftId)
            let _: SessionScheduleMutationAck = try await api.delete(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSid)/schedule-drafts/\(encodedDraftId)",
                body: SessionScheduleActionBody(
                    requestId: Self.makeScheduleRequestId(),
                    expectedRevision: expectedRevision
                ),
                bearerToken: context.token
            )
        }
    }

    package func pauseSessionSchedule(
        sessionId: String,
        scheduleId: String,
        expectedRevision: String
    ) async throws {
        try await execute { context in
            let encodedSid = try segment(sessionId)
            let encodedScheduleId = try segment(scheduleId)
            let _: SessionScheduleMutationAck = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSid)/schedules/\(encodedScheduleId)/pause",
                body: SessionScheduleActionBody(
                    requestId: Self.makeScheduleRequestId(),
                    expectedRevision: expectedRevision
                ),
                bearerToken: context.token
            )
        }
    }

    package func resumeSessionSchedule(
        sessionId: String,
        scheduleId: String,
        expectedRevision: String
    ) async throws {
        try await execute { context in
            let encodedSid = try segment(sessionId)
            let encodedScheduleId = try segment(scheduleId)
            let _: SessionScheduleMutationAck = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSid)/schedules/\(encodedScheduleId)/resume",
                body: SessionScheduleActionBody(
                    requestId: Self.makeScheduleRequestId(),
                    expectedRevision: expectedRevision
                ),
                bearerToken: context.token
            )
        }
    }

    package func runSessionScheduleNow(
        sessionId: String,
        scheduleId: String,
        expectedRevision: String
    ) async throws -> SessionScheduleRunResult {
        try await execute { context in
            let encodedSid = try segment(sessionId)
            let encodedScheduleId = try segment(scheduleId)
            let ack: SessionScheduleRunAckDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSid)/schedules/\(encodedScheduleId)/run",
                body: SessionScheduleActionBody(
                    requestId: Self.makeScheduleRequestId(),
                    expectedRevision: expectedRevision
                ),
                bearerToken: context.token
            )
            return ack.domain
        }
    }
}
