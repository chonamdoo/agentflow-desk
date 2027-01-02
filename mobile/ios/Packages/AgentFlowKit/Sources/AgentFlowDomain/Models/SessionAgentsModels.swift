import Foundation

public enum SessionAgentsContract {
    public static let schema = "desk-session-agents/1"
    public static let eventType = "session_agents"
    public static let updatedAction = "updated"
    public static let defaultLimit = 50
}

public enum SessionAgentsScope: String, Codable, CaseIterable, Identifiable, Sendable, Equatable, Hashable {
    case active
    case past

    public var id: String { rawValue }

    public var labelKo: String {
        switch self {
        case .active: return "작업 중"
        case .past: return "이전 실행"
        }
    }
}

public enum SessionAgentsObservation: Codable, Sendable, Equatable, Hashable {
    case observed
    case unsupported
    case unobservable
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "observed": self = .observed
        case "unsupported": self = .unsupported
        case "unobservable": self = .unobservable
        default: self = .unknown(rawValue)
        }
    }

    public var rawValue: String {
        switch self {
        case .observed: return "observed"
        case .unsupported: return "unsupported"
        case .unobservable: return "unobservable"
        case .unknown(let raw): return raw
        }
    }

    public var isObserved: Bool {
        self == .observed
    }

    public var noticeKo: String? {
        switch self {
        case .observed:
            return nil
        case .unsupported:
            return "이 제공자는 팀원 활동을 알려 주지 않아 전체 수를 확인할 수 없어요."
        case .unobservable, .unknown:
            return "지금은 일부 에이전트 상태를 읽을 수 없어 전체 수를 확인할 수 없어요."
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        self.init(rawValue: try container.decode(String.self))
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }
}

public struct SessionAgentCounts: Codable, Sendable, Equatable, Hashable {
    public let running: Int
    public let waiting: Int
    public let blocked: Int
    public let done: Int
    public let failed: Int
    public let cancelled: Int
    public let unconfirmed: Int
    public let active: Int
    public let past: Int
    public let total: Int

    public init(
        running: Int = 0,
        waiting: Int = 0,
        blocked: Int = 0,
        done: Int = 0,
        failed: Int = 0,
        cancelled: Int = 0,
        unconfirmed: Int = 0,
        active: Int = 0,
        past: Int = 0,
        total: Int = 0
    ) {
        self.running = running
        self.waiting = waiting
        self.blocked = blocked
        self.done = done
        self.failed = failed
        self.cancelled = cancelled
        self.unconfirmed = unconfirmed
        self.active = active
        self.past = past
        self.total = total
    }
}

public enum SessionAgentTarget: Codable, Sendable, Equatable, Hashable {
    case session(sessionId: String)
    case run(runId: String)
    case task(sessionId: String, taskId: String)
    case teammate(sessionId: String, threadId: String?, turnId: String?, itemId: String?)
    case unknown(String)

    private enum CodingKeys: String, CodingKey {
        case type, sessionId, runId, taskId, threadId, turnId, itemId
    }

    public var isNavigable: Bool {
        switch self {
        case .session(let sessionId):
            return !sessionId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case .task(let sessionId, let taskId):
            return !sessionId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !taskId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case .teammate(let sessionId, let threadId, _, let itemId):
            let cleanSession = sessionId.trimmingCharacters(in: .whitespacesAndNewlines)
            let hasThread = threadId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            let hasItem = itemId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            return !cleanSession.isEmpty && (hasThread || hasItem)
        case .run, .unknown:
            return false
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let rawType = (try container.decodeIfPresent(String.self, forKey: .type) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        switch rawType {
        case "session":
            if let sessionId = try container.decodeIfPresent(String.self, forKey: .sessionId)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
               !sessionId.isEmpty {
                self = .session(sessionId: sessionId)
            } else {
                self = .unknown(rawType)
            }
        case "run":
            if let runId = try container.decodeIfPresent(String.self, forKey: .runId)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
               !runId.isEmpty {
                self = .run(runId: runId)
            } else {
                self = .unknown(rawType)
            }
        case "task":
            if let sessionId = try container.decodeIfPresent(String.self, forKey: .sessionId)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
               !sessionId.isEmpty,
               let taskId = try container.decodeIfPresent(String.self, forKey: .taskId)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
               !taskId.isEmpty {
                self = .task(sessionId: sessionId, taskId: taskId)
            } else {
                self = .unknown(rawType)
            }
        case "teammate":
            if let sessionId = try container.decodeIfPresent(String.self, forKey: .sessionId)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
               !sessionId.isEmpty {
                let rawThreadId = try container.decodeIfPresent(String.self, forKey: .threadId)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let threadId = (rawThreadId?.isEmpty == false) ? rawThreadId : nil
                let rawTurnId = try container.decodeIfPresent(String.self, forKey: .turnId)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let turnId = (rawTurnId?.isEmpty == false) ? rawTurnId : nil
                let rawItemId = try container.decodeIfPresent(String.self, forKey: .itemId)?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let itemId = (rawItemId?.isEmpty == false) ? rawItemId : nil
                if threadId != nil || itemId != nil {
                    self = .teammate(sessionId: sessionId, threadId: threadId, turnId: turnId, itemId: itemId)
                } else {
                    self = .unknown(rawType)
                }
            } else {
                self = .unknown(rawType)
            }
        default:
            self = .unknown(rawType)
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case .session(let sessionId):
            try container.encode("session", forKey: .type)
            try container.encode(sessionId, forKey: .sessionId)
        case .run(let runId):
            try container.encode("run", forKey: .type)
            try container.encode(runId, forKey: .runId)
        case .task(let sessionId, let taskId):
            try container.encode("task", forKey: .type)
            try container.encode(sessionId, forKey: .sessionId)
            try container.encode(taskId, forKey: .taskId)
        case .teammate(let sessionId, let threadId, let turnId, let itemId):
            try container.encode("teammate", forKey: .type)
            try container.encode(sessionId, forKey: .sessionId)
            try container.encodeIfPresent(threadId, forKey: .threadId)
            try container.encodeIfPresent(turnId, forKey: .turnId)
            try container.encodeIfPresent(itemId, forKey: .itemId)
        case .unknown(let rawType):
            try container.encode(rawType, forKey: .type)
        }
    }
}

public enum SessionAgentTargetResolver {
    public static func resolveTeammateSubagentId(
        targetItemId: String?,
        targetTurnId: String? = nil,
        targetThreadId: String?,
        in subagents: [SessionObservedSubagent]
    ) -> String? {
        if let wantedItemId = targetItemId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !wantedItemId.isEmpty,
           let matchedByItem = subagents.first(where: { $0.id == wantedItemId }) {
            return matchedByItem.id
        }
        let wantedThreadId = targetThreadId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanThreadId = (wantedThreadId?.isEmpty == false) ? wantedThreadId : nil
        if let wantedTurnId = targetTurnId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !wantedTurnId.isEmpty,
           let cleanThreadId,
           let matchedByTurnAndThread = subagents.last(where: {
               $0.turnId == wantedTurnId && $0.childThreadId == cleanThreadId
           }) {
            return matchedByTurnAndThread.id
        }
        if let cleanThreadId,
           let matchedByThread = subagents.last(where: { $0.childThreadId == cleanThreadId }) {
            return matchedByThread.id
        }
        return nil
    }
}

public enum SessionAgentTimeFormatter {
    public static func parseRFC3339(_ raw: String?) -> Date? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let bytes = Array(trimmed.utf8)
        guard bytes.count >= 20 else { return nil }

        func digit(_ index: Int) -> Int? {
            guard index >= 0, index < bytes.count else { return nil }
            let value = bytes[index]
            guard value >= 48, value <= 57 else { return nil }
            return Int(value - 48)
        }

        func number(_ start: Int, _ length: Int) -> Int? {
            var acc = 0
            for offset in 0..<length {
                guard let d = digit(start + offset) else { return nil }
                acc = acc * 10 + d
            }
            return acc
        }

        let sep = bytes[10]
        guard bytes[4] == UInt8(ascii: "-"),
              bytes[7] == UInt8(ascii: "-"),
              (sep == UInt8(ascii: "T") || sep == UInt8(ascii: "t") || sep == UInt8(ascii: " ")),
              bytes[13] == UInt8(ascii: ":"),
              bytes[16] == UInt8(ascii: ":") else {
            return nil
        }

        guard let year = number(0, 4), year >= 1583,
              let month = number(5, 2), (1...12).contains(month),
              let day = number(8, 2), day >= 1,
              let hour = number(11, 2), hour < 24,
              let minute = number(14, 2), minute < 60,
              let second = number(17, 2), second < 60 else {
            return nil
        }

        let isLeap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
        let monthLength = month == 2 ? (isLeap ? 29 : 28) : ([4, 6, 9, 11].contains(month) ? 30 : 31)
        guard day <= monthLength else { return nil }

        var index = 19
        var subseconds = 0.0
        if index < bytes.count, bytes[index] == UInt8(ascii: ".") {
            index += 1
            let fracStart = index
            var weight = 0.1
            while index < bytes.count, let d = digit(index) {
                if weight >= 1e-9 {
                    subseconds += Double(d) * weight
                    weight *= 0.1
                }
                index += 1
            }
            guard index > fracStart else { return nil }
        }

        guard index < bytes.count else { return nil }
        let offsetSeconds: Int
        let zoneMarker = bytes[index]
        if zoneMarker == UInt8(ascii: "Z") || zoneMarker == UInt8(ascii: "z") {
            guard index + 1 == bytes.count else { return nil }
            offsetSeconds = 0
        } else if zoneMarker == UInt8(ascii: "+") || zoneMarker == UInt8(ascii: "-") {
            let sign = zoneMarker == UInt8(ascii: "+") ? 1 : -1
            let remaining = bytes.count - (index + 1)
            if remaining == 5, bytes[index + 3] == UInt8(ascii: ":") {
                guard let tzHour = number(index + 1, 2), tzHour < 24,
                      let tzMinute = number(index + 4, 2), tzMinute < 60 else {
                    return nil
                }
                offsetSeconds = sign * (tzHour * 3_600 + tzMinute * 60)
            } else if remaining == 4 {
                guard let tzHour = number(index + 1, 2), tzHour < 24,
                      let tzMinute = number(index + 3, 2), tzMinute < 60 else {
                    return nil
                }
                offsetSeconds = sign * (tzHour * 3_600 + tzMinute * 60)
            } else {
                return nil
            }
        } else {
            return nil
        }

        let marchYear = month <= 2 ? year - 1 : year
        let marchMonth = month <= 2 ? month + 9 : month - 3
        let days = marchYear * 365 + marchYear / 4 - marchYear / 100 + marchYear / 400
            + (153 * marchMonth + 2) / 5 + day - 719_469
        let utcSeconds = days * 86_400 + hour * 3_600 + minute * 60 + second - offsetSeconds
        return Date(timeIntervalSince1970: Double(utcSeconds) + subseconds)
    }

    public static func formatTimeRange(
        startedAt: String?,
        endedAt: String?,
        timeZone: TimeZone = .current
    ) -> String? {
        let start = parseRFC3339(startedAt)
        let end = parseRFC3339(endedAt)
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone

        func formatDateTime(_ date: Date) -> String {
            let comps = calendar.dateComponents([.month, .day, .hour, .minute], from: date)
            return String(
                format: "%02d/%02d %02d:%02d",
                comps.month ?? 0,
                comps.day ?? 0,
                comps.hour ?? 0,
                comps.minute ?? 0
            )
        }

        func formatTimeOnly(_ date: Date) -> String {
            let comps = calendar.dateComponents([.hour, .minute], from: date)
            return String(format: "%02d:%02d", comps.hour ?? 0, comps.minute ?? 0)
        }

        switch (start, end) {
        case let (start?, end?):
            let startText = formatDateTime(start)
            let endText = calendar.isDate(start, inSameDayAs: end)
                ? formatTimeOnly(end)
                : formatDateTime(end)
            return "시작 \(startText) · 종료 \(endText)"
        case let (start?, nil):
            return "시작 \(formatDateTime(start))"
        case let (nil, end?):
            return "종료 \(formatDateTime(end))"
        case (nil, nil):
            return nil
        }
    }
}

public struct SessionAgentItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let key: String
    public let parentKey: String?
    public let kind: String
    public let status: String
    public let title: String
    public let role: String?
    public let provider: String?
    public let model: String?
    public let reason: String?
    public let detail: String?
    public let attempt: Int?
    public let startedAt: String?
    public let endedAt: String?
    public let unobserved: [String]
    public let target: SessionAgentTarget?
    public let accountLabel: String?

    public var id: String { key }

    public init(
        key: String,
        parentKey: String? = nil,
        kind: String,
        status: String,
        title: String,
        role: String? = nil,
        provider: String? = nil,
        model: String? = nil,
        reason: String? = nil,
        detail: String? = nil,
        attempt: Int? = nil,
        startedAt: String? = nil,
        endedAt: String? = nil,
        unobserved: [String] = [],
        target: SessionAgentTarget? = nil,
        accountLabel: String? = nil
    ) {
        self.key = key
        let cleanParent = parentKey?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.parentKey = (cleanParent?.isEmpty == false) ? cleanParent : nil
        self.kind = kind
        self.status = status
        let cleanRole = role?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.role = (cleanRole?.isEmpty == false) ? cleanRole : nil
        let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cleanTitle.isEmpty {
            self.title = cleanTitle
        } else if let resolvedRole = self.role {
            self.title = resolvedRole
        } else {
            self.title = Self.fallbackTitleKo(forKind: kind)
        }
        let cleanProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.provider = (cleanProvider?.isEmpty == false) ? cleanProvider : nil
        let cleanModel = model?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.model = (cleanModel?.isEmpty == false) ? cleanModel : nil
        let cleanReason = reason?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.reason = (cleanReason?.isEmpty == false) ? cleanReason : nil
        let cleanDetail = detail?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.detail = (cleanDetail?.isEmpty == false) ? cleanDetail : nil
        self.attempt = attempt
        let cleanStarted = startedAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.startedAt = (cleanStarted?.isEmpty == false) ? cleanStarted : nil
        let cleanEnded = endedAt?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.endedAt = (cleanEnded?.isEmpty == false) ? cleanEnded : nil
        self.unobserved = unobserved
        self.target = target
        let cleanAccountLabel = accountLabel?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.accountLabel = (cleanAccountLabel?.isEmpty == false) ? cleanAccountLabel : nil
    }

    private static func fallbackTitleKo(forKind kind: String) -> String {
        switch kind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "task": return "작업"
        case "teammate": return "팀원"
        default: return "에이전트"
        }
    }

    private enum CodingKeys: String, CodingKey {
        case key, parentKey, kind, status, title, role, provider, model
        case reason, detail, attempt, startedAt, endedAt, unobserved, target, accountLabel
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let key = try container.decode(String.self, forKey: .key)
        let kind = try container.decodeIfPresent(String.self, forKey: .kind) ?? "teammate"
        let status = try container.decodeIfPresent(String.self, forKey: .status) ?? "unconfirmed"
        let rawTitle = try container.decodeIfPresent(String.self, forKey: .title) ?? ""
        self.init(
            key: key,
            parentKey: try container.decodeIfPresent(String.self, forKey: .parentKey),
            kind: kind,
            status: status,
            title: rawTitle,
            role: try container.decodeIfPresent(String.self, forKey: .role),
            provider: try container.decodeIfPresent(String.self, forKey: .provider),
            model: try container.decodeIfPresent(String.self, forKey: .model),
            reason: try container.decodeIfPresent(String.self, forKey: .reason),
            detail: try container.decodeIfPresent(String.self, forKey: .detail),
            attempt: try container.decodeIfPresent(Int.self, forKey: .attempt),
            startedAt: try container.decodeIfPresent(String.self, forKey: .startedAt),
            endedAt: try container.decodeIfPresent(String.self, forKey: .endedAt),
            unobserved: try container.decodeIfPresent([String].self, forKey: .unobserved) ?? [],
            target: try container.decodeIfPresent(SessionAgentTarget.self, forKey: .target),
            accountLabel: try container.decodeIfPresent(String.self, forKey: .accountLabel)
        )
    }

    public var isUnobservedChildren: Bool {
        unobserved.contains { $0.caseInsensitiveCompare("children") == .orderedSame }
    }

    public var isFailed: Bool {
        status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "failed"
    }

    public var kindLabelKo: String {
        Self.fallbackTitleKo(forKind: kind)
    }

    public var statusLabelKo: String {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "running": return "작업 중"
        case "waiting": return "대기 중"
        case "blocked": return "막힘"
        case "done": return "완료"
        case "failed": return "실패"
        case "cancelled", "canceled": return "취소됨"
        case "unconfirmed": return "확인할 수 없음"
        default: return "확인할 수 없음"
        }
    }

    public var statusTone: StatusTone {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "running": return .running
        case "waiting", "blocked", "unconfirmed": return .needs
        case "done": return .done
        case "failed": return .failed
        default: return .idle
        }
    }

    public var reasonLabelKo: String? {
        guard let raw = reason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            return nil
        }
        switch raw {
        case "superseded": return "새 시도로 대체됨"
        case "turn": return "차례 대기"
        case "approval": return "승인 대기"
        case "usage_limit": return "사용량 한도"
        case "declined": return "거절됨"
        case "question": return "질문 대기"
        case "result": return "결과 확인 대기"
        case "dependency": return "선행 작업 대기"
        case "slot": return "실행 자리 대기"
        case "host_hold": return "실행 대기"
        case "turn_failed": return "실행 실패"
        case "start_unknown": return "시작 미확인"
        case "estop": return "긴급 중지"
        case "user": return "사용자 일시 정지"
        case "server_restarted": return "서버 재시작"
        case "turn_interrupted": return "실행 중단됨"
        case "no_result": return "제출된 결과 없음"
        case "run_needs_you": return "사용자 확인 필요"
        case "run_blocked": return "실행 막힘"
        case "start_failed": return "시작 실패"
        case "run_failed": return "작업 실패"
        case "cancelled", "canceled": return "취소됨"
        case "send": return "전달 실패"
        case "send_check": return "전달 확인 필요"
        case "provider_mcp_unsupported": return "도구 연결 미지원"
        case "worker_permission": return "실행 권한 필요"
        case "worker_not_attached": return "작업자 연결 끊김"
        case "provider_disabled": return "프로바이더 비활성화"
        case "unknown_provider": return "알 수 없는 프로바이더"
        case "unsupported_af_coding_provider": return "코딩 실행기 미지원"
        case "provider_not_selected": return "프로바이더 미선택"
        case "withdrawn": return "철회됨"
        default: return "확인 필요"
        }
    }

    public func parentLabelKo(parentTitle: String?) -> String? {
        guard let cleanKey = parentKey?.trimmingCharacters(in: .whitespacesAndNewlines),
              !cleanKey.isEmpty else {
            return nil
        }
        if let cleanTitle = parentTitle?.trimmingCharacters(in: .whitespacesAndNewlines),
           !cleanTitle.isEmpty {
            return "상위 · \(cleanTitle)"
        }
        let lower = cleanKey.lowercased()
        if lower.hasPrefix("task:") {
            return "상위 작업 소속"
        }
        if lower.hasPrefix("thread:") || lower.hasPrefix("teammate:") {
            return "상위 팀원 소속"
        }
        return "상위 에이전트 소속"
    }

    public func formattedTimeRange(timeZone: TimeZone = .current) -> String? {
        SessionAgentTimeFormatter.formatTimeRange(
            startedAt: startedAt,
            endedAt: endedAt,
            timeZone: timeZone
        )
    }
}

public struct SessionAgentsPage: Codable, Sendable, Equatable, Hashable {
    public let schema: String
    public let sessionId: String
    public let projectId: String?
    public let scope: SessionAgentsScope
    public let revision: String
    public let observation: SessionAgentsObservation
    public let unobserved: [String]
    public let counts: SessionAgentCounts?
    public let taskCounts: SessionAgentCounts?
    public let items: [SessionAgentItem]
    public let nextCursor: String?

    public init(
        schema: String = SessionAgentsContract.schema,
        sessionId: String,
        projectId: String? = nil,
        scope: SessionAgentsScope,
        revision: String,
        observation: SessionAgentsObservation,
        unobserved: [String] = [],
        counts: SessionAgentCounts? = nil,
        taskCounts: SessionAgentCounts? = nil,
        items: [SessionAgentItem] = [],
        nextCursor: String? = nil
    ) {
        self.schema = schema
        self.sessionId = sessionId
        self.projectId = projectId
        self.scope = scope
        self.revision = revision
        self.observation = observation
        self.unobserved = unobserved
        self.counts = counts
        self.taskCounts = taskCounts
        self.items = items
        self.nextCursor = nextCursor
    }

    private enum CodingKeys: String, CodingKey {
        case schema, sessionId, projectId, scope, revision, observation, unobserved
        case counts, taskCounts, items, nextCursor
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let schema = try container.decode(String.self, forKey: .schema)
        guard schema == SessionAgentsContract.schema else {
            throw DecodingError.dataCorruptedError(
                forKey: .schema,
                in: container,
                debugDescription: "Unsupported session agents schema: \(schema)"
            )
        }
        self.schema = schema
        self.sessionId = try container.decode(String.self, forKey: .sessionId)
        let rawProjectId = try container.decodeIfPresent(String.self, forKey: .projectId)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.projectId = (rawProjectId?.isEmpty == false) ? rawProjectId : nil
        self.scope = try container.decode(SessionAgentsScope.self, forKey: .scope)
        self.revision = try container.decode(String.self, forKey: .revision)
        self.observation = try container.decode(SessionAgentsObservation.self, forKey: .observation)
        self.unobserved = try container.decodeIfPresent([String].self, forKey: .unobserved) ?? []
        self.counts = try container.decodeIfPresent(SessionAgentCounts.self, forKey: .counts)
        self.taskCounts = try container.decodeIfPresent(SessionAgentCounts.self, forKey: .taskCounts)
        self.items = try container.decodeIfPresent([SessionAgentItem].self, forKey: .items) ?? []
        let rawCursor = try container.decodeIfPresent(String.self, forKey: .nextCursor)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.nextCursor = (rawCursor?.isEmpty == false) ? rawCursor : nil
    }

    public var isCountUnobservable: Bool {
        !observation.isObserved || counts == nil
    }

    public func clearingNextCursor() -> SessionAgentsPage {
        SessionAgentsPage(
            schema: schema,
            sessionId: sessionId,
            projectId: projectId,
            scope: scope,
            revision: revision,
            observation: observation,
            unobserved: unobserved,
            counts: counts,
            taskCounts: taskCounts,
            items: items,
            nextCursor: nil
        )
    }

    public func scopeCountBadge(
        for tabScope: SessionAgentsScope,
        loadedItemsCount: Int? = nil
    ) -> String? {
        let loadedCount = max(loadedItemsCount ?? items.count, items.count)
        if tabScope == scope && nextCursor != nil && loadedCount > 0 {
            return "\(loadedCount)+"
        }
        guard !isCountUnobservable, let counts else {
            return nil
        }
        let value = tabScope == .active ? counts.active : counts.past
        return String(value)
    }

    public var summaryCountsLineKo: String? {
        guard !isCountUnobservable, let counts, counts.total > 0 else {
            return nil
        }
        var parts = ["전체 \(counts.total)"]
        if counts.running > 0 { parts.append("작업 중 \(counts.running)") }
        if counts.waiting > 0 { parts.append("대기 \(counts.waiting)") }
        if counts.blocked > 0 { parts.append("막힘 \(counts.blocked)") }
        if counts.done > 0 { parts.append("완료 \(counts.done)") }
        if counts.failed > 0 { parts.append("실패 \(counts.failed)") }
        if counts.cancelled > 0 { parts.append("취소 \(counts.cancelled)") }
        if counts.unconfirmed > 0 { parts.append("미확인 \(counts.unconfirmed)") }
        return parts.joined(separator: " · ")
    }

    public func trailingSummaryKo(loadedItemsCount: Int? = nil) -> String {
        let loadedCount = max(loadedItemsCount ?? items.count, items.count)
        if isCountUnobservable {
            if let taskCounts, taskCounts.total > 0 {
                return "작업 \(taskCounts.active)/\(taskCounts.total) · 확인할 수 없음"
            }
            return "확인할 수 없음"
        }
        guard let counts else {
            return "확인할 수 없음"
        }
        if nextCursor != nil && loadedCount > 0 {
            if scope == .active {
                if counts.failed > 0 {
                    return "작업 중 \(loadedCount)+ · 실패 \(counts.failed)"
                }
                if counts.past > 0 {
                    return "작업 중 \(loadedCount)+ · 이전 \(counts.past)"
                }
                return "작업 중 \(loadedCount)+"
            } else {
                if counts.failed > 0 {
                    return "이전 \(loadedCount)+ · 실패 \(counts.failed)"
                }
                if counts.active > 0 {
                    return "작업 중 \(counts.active) · 이전 \(loadedCount)+"
                }
                return "이전 \(loadedCount)+"
            }
        }
        if counts.total <= 0 {
            return "없음"
        }
        if counts.failed > 0 {
            return counts.active > 0
                ? "작업 중 \(counts.active) · 실패 \(counts.failed)"
                : "실패 \(counts.failed)"
        }
        if counts.active > 0 && counts.past > 0 {
            return "작업 중 \(counts.active) · 이전 \(counts.past)"
        }
        if counts.active > 0 {
            return "작업 중 \(counts.active)"
        }
        return "이전 \(counts.past)"
    }

    public var trailingSummaryKo: String {
        trailingSummaryKo(loadedItemsCount: items.count)
    }

    public var unobservableBannerReasonKo: String {
        let base = observation.noticeKo ?? "일부 에이전트 상태를 확인할 수 없어요."
        if let taskCounts {
            return "\(base)\n작업 기록: 작업 중 \(taskCounts.active) · 이전 \(taskCounts.past) · 전체 \(taskCounts.total)"
        }
        return base
    }
}

public struct SessionAgentsRealtimeEvent: Codable, Sendable, Equatable, Hashable {
    public let action: String
    public let projectId: String?
    public let sessionId: String
    public let revision: String
    public let at: String

    public init(
        action: String,
        projectId: String? = nil,
        sessionId: String,
        revision: String,
        at: String
    ) {
        self.action = action
        self.projectId = projectId
        self.sessionId = sessionId
        self.revision = revision
        self.at = at
    }

    public func matches(sessionId targetSessionId: String) -> Bool {
        sessionId == targetSessionId
    }
}

public enum SessionAgentsStreamEvent: Sendable, Equatable {
    case updated(SessionAgentsRealtimeEvent)
    case resync
    case disconnected
}
