import Foundation

public struct SessionScheduleQuestion: Sendable, Equatable, Codable {
    public let field: String
    public let reason: String

    public init(field: String, reason: String) {
        self.field = field
        self.reason = reason
    }
}

public struct SessionScheduleTiming: Sendable, Equatable {
    public let timezone: String?
    public let summaryKo: String

    public init(timezone: String?, summaryKo: String) {
        self.timezone = timezone
        self.summaryKo = summaryKo
    }
}

public struct SessionScheduleRunInfo: Sendable, Equatable, Identifiable {
    public let id: String
    public let status: String
    public let reason: String?
    public let createdAtMs: Int64

    public init(id: String, status: String, reason: String?, createdAtMs: Int64) {
        self.id = id
        self.status = status
        self.reason = reason
        self.createdAtMs = createdAtMs
    }

    public var isFailure: Bool {
        status == "failed" || status == "skipped" || status == "denied"
    }
}

public struct SessionScheduleDraft: Sendable, Equatable, Identifiable {
    public let id: String
    public let sessionId: String
    public let revision: String
    public let state: String
    public let title: String
    public let promptMd: String
    public let timing: SessionScheduleTiming?
    public let nextRunsMs: [Int64]
    public let autonomy: String?
    public let questions: [SessionScheduleQuestion]

    public init(
        id: String,
        sessionId: String,
        revision: String,
        state: String,
        title: String,
        promptMd: String,
        timing: SessionScheduleTiming?,
        nextRunsMs: [Int64],
        autonomy: String?,
        questions: [SessionScheduleQuestion]
    ) {
        self.id = id
        self.sessionId = sessionId
        self.revision = revision
        self.state = state
        self.title = title
        self.promptMd = promptMd
        self.timing = timing
        self.nextRunsMs = nextRunsMs
        self.autonomy = autonomy
        self.questions = questions
    }

    public var isReadyToConfirm: Bool {
        state == "ready" && !nextRunsMs.isEmpty && (autonomy?.isEmpty == false)
    }
}

public struct SessionScheduleItem: Sendable, Equatable, Identifiable {
    public let id: String
    public let sessionId: String
    public let revision: String
    public let state: String
    public let pauseReason: String?
    public let title: String
    public let promptMd: String
    public let timing: SessionScheduleTiming?
    public let autonomy: String?
    public let nextRunsMs: [Int64]
    public let lastRun: SessionScheduleRunInfo?
    public let activeRun: SessionScheduleRunInfo?
    public let allowedActions: Set<String>

    public init(
        id: String,
        sessionId: String,
        revision: String,
        state: String,
        pauseReason: String?,
        title: String,
        promptMd: String,
        timing: SessionScheduleTiming?,
        autonomy: String?,
        nextRunsMs: [Int64],
        lastRun: SessionScheduleRunInfo?,
        activeRun: SessionScheduleRunInfo?,
        allowedActions: Set<String>
    ) {
        self.id = id
        self.sessionId = sessionId
        self.revision = revision
        self.state = state
        self.pauseReason = pauseReason
        self.title = title
        self.promptMd = promptMd
        self.timing = timing
        self.autonomy = autonomy
        self.nextRunsMs = nextRunsMs
        self.lastRun = lastRun
        self.activeRun = activeRun
        self.allowedActions = allowedActions
    }

    public var isActive: Bool { state == "active" }
    public var canRunNow: Bool { allowedActions.contains("run") }
    public var canPause: Bool { allowedActions.contains("pause") }
    public var canResume: Bool { allowedActions.contains("resume") }
}

public struct SessionSchedulesSnapshot: Sendable, Equatable {
    public let sessionId: String
    public let revision: String
    public let automationsEnabled: Bool
    public let canManage: Bool
    public let accessReason: String?
    public let drafts: [SessionScheduleDraft]
    public let schedules: [SessionScheduleItem]
    public let isSupported: Bool

    public init(
        sessionId: String,
        revision: String,
        automationsEnabled: Bool,
        canManage: Bool,
        accessReason: String?,
        drafts: [SessionScheduleDraft],
        schedules: [SessionScheduleItem],
        isSupported: Bool = true
    ) {
        self.sessionId = sessionId
        self.revision = revision
        self.automationsEnabled = automationsEnabled
        self.canManage = canManage
        self.accessReason = accessReason
        self.drafts = drafts
        self.schedules = schedules
        self.isSupported = isSupported
    }

    public static func empty(sessionId: String, isSupported: Bool = true) -> SessionSchedulesSnapshot {
        SessionSchedulesSnapshot(
            sessionId: sessionId,
            revision: "",
            automationsEnabled: true,
            canManage: false,
            accessReason: nil,
            drafts: [],
            schedules: [],
            isSupported: isSupported
        )
    }

    public var activeCount: Int {
        schedules.count(where: \.isActive)
    }

    public var openDraftCount: Int {
        drafts.count { $0.state == "ready" || $0.state == "needs_input" }
    }

    public var trailingSummaryKo: String {
        if !isSupported { return "미지원" }
        var parts: [String] = []
        if activeCount > 0 {
            parts.append("\(activeCount)개 활성")
        } else if !schedules.isEmpty {
            parts.append("일시정지 \(schedules.count)")
        }
        if openDraftCount > 0 {
            parts.append("초안 \(openDraftCount)")
        }
        return parts.isEmpty ? "없음" : parts.joined(separator: " · ")
    }

    public static func formatRunTimeMs(_ ms: Int64, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        let date = Date(timeIntervalSince1970: Double(ms) / 1000.0)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let formatter = DateFormatter()
        formatter.calendar = calendar
        formatter.timeZone = timeZone
        formatter.locale = Locale(identifier: "ko_KR")
        if calendar.isDate(date, inSameDayAs: now) {
            formatter.dateFormat = "HH:mm"
        } else {
            formatter.dateFormat = "M월 d일 HH:mm"
        }
        return formatter.string(from: date)
    }
}
