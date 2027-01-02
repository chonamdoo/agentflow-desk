import AgentFlowAGUI
import AgentFlowDomain
import Foundation

private enum SessionScheduleTimingParser {
    static func intValue(_ value: JsonValue?) -> Int? {
        switch value {
        case .int(let n):
            return Int(n)
        case .double(let d):
            return Int(d)
        default:
            return nil
        }
    }

    static func parse(_ raw: JsonValue?) -> SessionScheduleTiming? {
        guard let object = raw?.objectValue else { return nil }
        let timezone = object["timezone"]?.stringValue
        let mode = (object["scheduleMode"]?.stringValue ?? object["mode"]?.stringValue ?? object["kind"]?.stringValue ?? "").lowercased()
        let timeOfDay = object["timeOfDay"]?.stringValue
        let intervalHours = intValue(object["intervalHours"])
        let intervalMinutes = intValue(object["intervalMinutes"])
        let cron = object["cron"]?.stringValue

        let summary: String
        if let intervalHours, intervalHours == 1 {
            summary = "매시간"
        } else if let intervalHours, intervalHours > 1 {
            summary = "\(intervalHours)시간마다"
        } else if let intervalMinutes, intervalMinutes > 0 {
            summary = "\(intervalMinutes)분마다"
        } else if mode == "daily" || mode == "everyday" {
            summary = timeOfDay.map { "매일 \($0)" } ?? "매일"
        } else if mode == "weekly" {
            summary = timeOfDay.map { "매주 \($0)" } ?? "매주"
        } else if mode == "monthly" {
            summary = timeOfDay.map { "매월 \($0)" } ?? "매월"
        } else if let cron, !cron.isEmpty {
            summary = cron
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
            if [404, 405, 501].contains(response.statusCode) {
                return .empty(sessionId: sessionId, isSupported: false)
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
    ) async throws {
        try await execute { context in
            let encodedSid = try segment(sessionId)
            let encodedScheduleId = try segment(scheduleId)
            let _: SessionScheduleMutationAck = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSid)/schedules/\(encodedScheduleId)/run",
                body: SessionScheduleActionBody(
                    requestId: Self.makeScheduleRequestId(),
                    expectedRevision: expectedRevision
                ),
                bearerToken: context.token
            )
        }
    }
}
