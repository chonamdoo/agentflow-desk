import Foundation

public enum PmWorkTasksContract {
    public static let schema = "desk-work-tasks/1"
    public static let workRequestPrefix = "wreq-"
    public static let workTaskPurpose = "work_task"
    public static let eventType = "work_tasks"
    public static let updatedAction = "updated"
    public static let sendConfirmedOptionId = "sent"
    public static let sendNotSentOptionId = "not_sent"

    public static func isWorkRequestId(_ raw: String?) -> Bool {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return false
        }
        return trimmed.hasPrefix(workRequestPrefix)
    }

    public static func isWorkTaskPurpose(_ raw: String?) -> Bool {
        raw?.trimmingCharacters(in: .whitespacesAndNewlines) == workTaskPurpose
    }
}

public enum PmWorkTaskStatus: Codable, Sendable, Equatable, Hashable {
    case notStarted
    case waiting
    case running
    case needsReview
    case paused
    case failed
    case done
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "not_started": self = .notStarted
        case "waiting": self = .waiting
        case "running": self = .running
        case "needs_review": self = .needsReview
        case "paused": self = .paused
        case "failed": self = .failed
        case "done": self = .done
        default: self = .unknown(rawValue)
        }
    }

    public var rawValue: String {
        switch self {
        case .notStarted: return "not_started"
        case .waiting: return "waiting"
        case .running: return "running"
        case .needsReview: return "needs_review"
        case .paused: return "paused"
        case .failed: return "failed"
        case .done: return "done"
        case .unknown(let raw): return raw
        }
    }

    public var labelKo: String {
        switch self {
        case .notStarted: return "시작 전"
        case .waiting: return "대기"
        case .running: return "진행 중"
        case .needsReview: return "확인 필요"
        case .paused: return "멈춤"
        case .failed: return "실패"
        case .done: return "완료"
        case .unknown: return "확인 필요"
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

public enum PmWorkTaskCompletion: Codable, Sendable, Equatable, Hashable {
    case checks
    case humanChoice
    case humanApproval
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "checks": self = .checks
        case "human_choice": self = .humanChoice
        case "human_approval": self = .humanApproval
        default: self = .unknown(rawValue)
        }
    }

    public var rawValue: String {
        switch self {
        case .checks: return "checks"
        case .humanChoice: return "human_choice"
        case .humanApproval: return "human_approval"
        case .unknown(let raw): return raw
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

public enum PmWorkTaskRequestType: Codable, Sendable, Equatable, Hashable {
    case result
    case question
    case send
    case sendCheck
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "result": self = .result
        case "question": self = .question
        case "send": self = .send
        case "send_check": self = .sendCheck
        default: self = .unknown(rawValue)
        }
    }

    public var rawValue: String {
        switch self {
        case .result: return "result"
        case .question: return "question"
        case .send: return "send"
        case .sendCheck: return "send_check"
        case .unknown(let raw): return raw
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

public struct PmWorkTaskOption: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String

    public init(id: String, title: String) {
        self.id = id
        self.title = title
    }
}

public struct PmWorkTaskDependency: Codable, Sendable, Equatable, Hashable {
    public let ref: String
    public let title: String

    public init(ref: String, title: String) {
        self.ref = ref
        self.title = title
    }
}

public struct PmWorkTaskTodoProgress: Codable, Sendable, Equatable, Hashable {
    public let done: Int
    public let total: Int

    public init(done: Int, total: Int) {
        self.done = done
        self.total = total
    }
}

public struct PmWorkTaskChildrenCounts: Codable, Sendable, Equatable, Hashable {
    public let running: Int
    public let waiting: Int
    public let blocked: Int
    public let done: Int
    public let failed: Int
    public let cancelled: Int
    public let unconfirmed: Int

    public init(
        running: Int = 0,
        waiting: Int = 0,
        blocked: Int = 0,
        done: Int = 0,
        failed: Int = 0,
        cancelled: Int = 0,
        unconfirmed: Int = 0
    ) {
        self.running = running
        self.waiting = waiting
        self.blocked = blocked
        self.done = done
        self.failed = failed
        self.cancelled = cancelled
        self.unconfirmed = unconfirmed
    }

    public var total: Int {
        running + waiting + blocked + done + failed + cancelled + unconfirmed
    }

    public var activeCount: Int {
        running + waiting + blocked
    }

    public var summaryLabelKo: String? {
        guard total > 0 else { return nil }
        var parts: [String] = []
        if running > 0 { parts.append("실행 \(running)") }
        if waiting > 0 { parts.append("대기 \(waiting)") }
        if blocked > 0 { parts.append("한도 \(blocked)") }
        if done > 0 { parts.append("완료 \(done)") }
        if failed > 0 { parts.append("실패 \(failed)") }
        if cancelled > 0 { parts.append("취소 \(cancelled)") }
        if unconfirmed > 0 { parts.append("확인할 수 없음 \(unconfirmed)") }
        return parts.joined(separator: " · ")
    }
}

public enum PmWorkTaskTeamState: Codable, Sendable, Equatable, Hashable {
    case running
    case stopping
    case stopped
    case finished
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "running": self = .running
        case "stopping": self = .stopping
        case "stopped": self = .stopped
        case "finished": self = .finished
        default: self = .unknown(rawValue)
        }
    }

    public var rawValue: String {
        switch self {
        case .running: return "running"
        case .stopping: return "stopping"
        case .stopped: return "stopped"
        case .finished: return "finished"
        case .unknown(let raw): return raw
        }
    }

    public var labelKo: String {
        switch self {
        case .running: return "팀 실행 중"
        case .stopping: return "팀 멈추는 중"
        case .stopped: return "팀 멈춤"
        case .finished: return "팀 완료"
        case .unknown: return "확인할 수 없음"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .running: return .running
        case .stopping, .unknown: return .needs
        case .stopped: return .idle
        case .finished: return .done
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

public enum PmWorkTaskTeamStopReason: Codable, Sendable, Equatable, Hashable {
    case user
    case estop
    case budget
    case timeout
    case serverRestarted
    case denied
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "user": self = .user
        case "estop": self = .estop
        case "budget": self = .budget
        case "timeout": self = .timeout
        case "server_restarted": self = .serverRestarted
        case "denied": self = .denied
        default: self = .unknown(rawValue)
        }
    }

    public var rawValue: String {
        switch self {
        case .user: return "user"
        case .estop: return "estop"
        case .budget: return "budget"
        case .timeout: return "timeout"
        case .serverRestarted: return "server_restarted"
        case .denied: return "denied"
        case .unknown(let raw): return raw
        }
    }

    public var labelKo: String? {
        switch self {
        case .user: return "사용자가 멈춤"
        case .estop: return "정지 정책으로 멈춤"
        case .budget: return "사용량 상한 도달"
        case .timeout: return "시간 초과로 멈춤"
        case .serverRestarted: return "서버 재시작으로 멈춤"
        case .denied: return "권한 거절로 멈춤"
        case .unknown(let raw):
            return raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : "확인할 수 없음"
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

public struct PmWorkTaskTeamSummary: Codable, Sendable, Equatable, Hashable {
    public let state: PmWorkTaskTeamState
    public let stopReason: PmWorkTaskTeamStopReason?
    public let usedTokens: Int64
    public let limitTokens: Int64
    public let usageComplete: Bool

    public init(
        state: PmWorkTaskTeamState,
        stopReason: PmWorkTaskTeamStopReason? = nil,
        usedTokens: Int64 = 0,
        limitTokens: Int64 = 0,
        usageComplete: Bool = true
    ) {
        self.state = state
        self.stopReason = stopReason
        self.usedTokens = usedTokens
        self.limitTokens = limitTokens
        self.usageComplete = usageComplete
    }

    public var isLimitStopped: Bool {
        state == .stopped && (stopReason == .budget || stopReason == .timeout)
    }

    public var isBudgetLimitReached: Bool {
        isLimitStopped
    }

    public func hasUnconfirmedFinish(children: PmWorkTaskChildrenCounts?) -> Bool {
        state == .finished && (children?.unconfirmed ?? 0) > 0
    }

    public func effectiveStateLabelKo(children: PmWorkTaskChildrenCounts?) -> String {
        if hasUnconfirmedFinish(children: children) {
            return "확인할 수 없음"
        }
        return state.labelKo
    }

    public func effectiveStateTone(children: PmWorkTaskChildrenCounts?) -> StatusTone {
        if hasUnconfirmedFinish(children: children) {
            return .needs
        }
        return state.tone
    }

    public var usageLabelKo: String {
        let prefix = usageComplete ? "" : "약 "
        let suffix = usageComplete ? "" : " (일부 추정)"
        if limitTokens > 0 {
            return "\(prefix)\(usedTokens.formatted()) / \(limitTokens.formatted()) 토큰\(suffix)"
        }
        return "\(prefix)\(usedTokens.formatted()) 토큰\(suffix)"
    }
}

public struct PmWorkTaskChildItem: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let parentId: String?
    public let title: String
    public let role: String?
    public let model: String?
    public let status: String
    public let waiting: String?
    public let unconfirmed: Bool
    public let summary: String?
    public let totalTokens: Int64?
    public let startedAt: String?
    public let endedAt: String?

    public init(
        id: String,
        parentId: String? = nil,
        title: String,
        role: String? = nil,
        model: String? = nil,
        status: String,
        waiting: String? = nil,
        unconfirmed: Bool = false,
        summary: String? = nil,
        totalTokens: Int64? = nil,
        startedAt: String? = nil,
        endedAt: String? = nil
    ) {
        self.id = id
        self.parentId = parentId
        self.title = title
        self.role = role
        self.model = model
        self.status = status
        self.waiting = waiting
        self.unconfirmed = unconfirmed
        self.summary = summary
        self.totalTokens = totalTokens
        self.startedAt = startedAt
        self.endedAt = endedAt
    }

    private enum CodingKeys: String, CodingKey {
        case id, parentId, title, role, model, status, waiting, unconfirmed, summary, totalTokens, startedAt, endedAt
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        self.parentId = try container.decodeIfPresent(String.self, forKey: .parentId)
        self.title = try container.decodeIfPresent(String.self, forKey: .title) ?? id
        self.role = try container.decodeIfPresent(String.self, forKey: .role)
        self.model = try container.decodeIfPresent(String.self, forKey: .model)
        self.status = try container.decodeIfPresent(String.self, forKey: .status) ?? "unknown"
        self.waiting = try container.decodeIfPresent(String.self, forKey: .waiting)
        self.unconfirmed = try container.decodeIfPresent(Bool.self, forKey: .unconfirmed) ?? false
        self.summary = try container.decodeIfPresent(String.self, forKey: .summary)
        self.totalTokens = try container.decodeIfPresent(Int64.self, forKey: .totalTokens)
        self.startedAt = try container.decodeIfPresent(String.self, forKey: .startedAt)
        self.endedAt = try container.decodeIfPresent(String.self, forKey: .endedAt)
    }

    private var isInProgressStatus: Bool {
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "in_progress", "running", "starting", "queued":
            return true
        default:
            return false
        }
    }

    public func isEffectivelyUnconfirmed(parentTeamActive: Bool = true) -> Bool {
        unconfirmed || (isInProgressStatus && !parentTeamActive)
    }

    public func effectiveStatusLabelKo(parentTeamActive: Bool = true) -> String {
        if isEffectivelyUnconfirmed(parentTeamActive: parentTeamActive) {
            return "확인할 수 없음"
        }
        if isInProgressStatus, let waitingLabelKo {
            return waitingLabelKo
        }
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "in_progress", "running", "starting": return "진행 중"
        case "queued": return "대기"
        case "completed", "done": return "완료"
        case "failed", "error": return "실패"
        case "cancelled", "canceled": return "취소됨"
        default: return "확인할 수 없음"
        }
    }

    public func effectiveStatusTone(parentTeamActive: Bool = true) -> StatusTone {
        if isEffectivelyUnconfirmed(parentTeamActive: parentTeamActive) {
            return .needs
        }
        if isInProgressStatus, waitingLabelKo != nil {
            return .needs
        }
        switch status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "in_progress", "running", "starting": return .running
        case "queued": return .idle
        case "completed", "done": return .done
        case "failed", "error": return .failed
        case "cancelled", "canceled": return .idle
        default: return .needs
        }
    }

    public var statusLabelKo: String {
        effectiveStatusLabelKo(parentTeamActive: true)
    }

    public var waitingLabelKo: String? {
        guard let raw = waiting?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty else {
            return nil
        }
        switch raw {
        case "approval": return "승인 대기"
        case "usage_limit", "rate_limit", "budget": return "한도 대기"
        case "turn": return "차례 대기"
        default: return "대기 중"
        }
    }
}

public enum PmWorkTaskUnblockTarget: Codable, Sendable, Equatable, Hashable {
    case projectPermission
    case permissionLimits
    case inbox
    case unknown(String)

    public init(rawValue: String) {
        switch rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "project_permission": self = .projectPermission
        case "permission_limits": self = .permissionLimits
        case "inbox": self = .inbox
        default: self = .unknown(rawValue)
        }
    }

    public var rawValue: String {
        switch self {
        case .projectPermission: return "project_permission"
        case .permissionLimits: return "permission_limits"
        case .inbox: return "inbox"
        case .unknown(let raw): return raw
        }
    }

    public var guidanceKo: String? {
        switch self {
        case .projectPermission: return "프로젝트 권한 설정에서 실행 권한을 확인해 주세요."
        case .permissionLimits: return "설정의 권한 상한을 확인해 주세요."
        case .inbox: return "확인 탭에서 대기 중인 요청을 처리해 주세요."
        case .unknown: return nil
        }
    }

    public var buttonLabelKo: String? {
        switch self {
        case .projectPermission: return "프로젝트 권한 설정"
        case .permissionLimits: return "권한 상한 설정"
        case .inbox: return "확인 탭 열기"
        case .unknown: return nil
        }
    }

    public var isKnown: Bool {
        if case .unknown = self {
            return false
        }
        return true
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

public struct PmWorkTaskPmSummary: Codable, Sendable, Equatable, Hashable {
    public let answerCount: Int
    public let latestAnswerAt: String?
    public let children: PmWorkTaskChildrenCounts?
    public let team: PmWorkTaskTeamSummary?
    public let unobserved: [String]

    public init(
        answerCount: Int,
        latestAnswerAt: String? = nil,
        children: PmWorkTaskChildrenCounts? = nil,
        team: PmWorkTaskTeamSummary? = nil,
        unobserved: [String] = []
    ) {
        self.answerCount = answerCount
        self.latestAnswerAt = latestAnswerAt
        self.children = children
        self.team = team
        self.unobserved = unobserved
    }

    private enum CodingKeys: String, CodingKey {
        case answerCount, latestAnswerAt, children, team, unobserved
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.answerCount = try container.decode(Int.self, forKey: .answerCount)
        self.latestAnswerAt = try container.decodeIfPresent(String.self, forKey: .latestAnswerAt)
        self.children = try container.decodeIfPresent(PmWorkTaskChildrenCounts.self, forKey: .children)
        self.team = try container.decodeIfPresent(PmWorkTaskTeamSummary.self, forKey: .team)
        self.unobserved = try container.decodeIfPresent([String].self, forKey: .unobserved) ?? []
    }

    public var isChildrenUnobserved: Bool {
        unobserved.contains("children")
    }

    public var hasTeamInfo: Bool {
        team != nil || (children?.total ?? 0) > 0 || isChildrenUnobserved
    }

    public var emptyTasksSummaryKo: String {
        if let team {
            if team.hasUnconfirmedFinish(children: children) {
                return "개별 작업 목록 없이 PM 팀 상태를 확인할 수 없어요."
            }
            switch team.state {
            case .stopped:
                return "개별 작업 목록 없이 PM 팀이 멈춰 있어요."
            case .finished:
                return "개별 작업 목록 없이 PM 팀 작업이 끝났어요."
            case .stopping:
                return "개별 작업 목록 없이 PM 팀이 멈추고 있어요."
            case .running:
                return "개별 작업 목록 없이 PM 팀이 동작하고 있어요."
            case .unknown:
                return "개별 작업 목록 없이 PM 팀 상태를 확인할 수 없어요."
            }
        }
        return "개별 작업 목록 없이 PM 팀 상태를 확인하고 있어요."
    }
}

public struct PmWorkTaskRequestRef: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let type: PmWorkTaskRequestType
    public let sessionId: String?
    public let title: String
    public let options: [PmWorkTaskOption]
    public let createdAt: String

    public init(
        id: String,
        type: PmWorkTaskRequestType,
        sessionId: String? = nil,
        title: String,
        options: [PmWorkTaskOption] = [],
        createdAt: String
    ) {
        self.id = id
        self.type = type
        self.sessionId = sessionId
        self.title = title
        self.options = options
        self.createdAt = createdAt
    }
}

public struct PmWorkTaskChoiceOption: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String
    public let format: String
    public let content: String

    public init(id: String, title: String, format: String, content: String) {
        self.id = id
        self.title = title
        self.format = format
        self.content = content
    }

    private enum CodingKeys: String, CodingKey {
        case id, title, format, content
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        self.title = try container.decode(String.self, forKey: .title)
        self.format = try container.decodeIfPresent(String.self, forKey: .format) ?? "markdown"
        self.content = try container.decode(String.self, forKey: .content)
    }
}

public struct PmWorkTaskSendContent: Codable, Sendable, Equatable, Hashable {
    public let connectorId: String
    public let kind: String
    public let accountLabel: String
    public let botId: String
    public let recipients: [String]
    public let subject: String?
    public let body: String
    public let threadId: String?

    public init(
        connectorId: String,
        kind: String,
        accountLabel: String,
        botId: String,
        recipients: [String],
        subject: String? = nil,
        body: String,
        threadId: String? = nil
    ) {
        self.connectorId = connectorId
        self.kind = kind
        self.accountLabel = accountLabel
        self.botId = botId
        self.recipients = recipients
        self.subject = subject
        self.body = body
        self.threadId = threadId
    }

    public func toOutboundSendPreview(payloadSha256: String) -> OutboundSendPreview {
        OutboundSendPreview(
            connectorId: connectorId,
            kind: kind,
            accountLabel: accountLabel,
            recipientsOrTarget: recipients,
            subject: subject,
            bodyPreview: body,
            attachmentCount: 0,
            attachmentSha256s: [],
            threadId: threadId,
            payloadSha256: payloadSha256,
            wireJson: nil
        )
    }
}

public enum PmWorkTaskRequestContent: Codable, Sendable, Equatable, Hashable {
    case choice(summary: String?, options: [PmWorkTaskChoiceOption])
    case approval(summary: String?, format: String, content: String)
    case question(context: String?)
    case send(PmWorkTaskSendContent)
    case sendCheck(PmWorkTaskSendContent)
    case unknown

    private struct ChoicePayload: Codable {
        let summary: String?
        let options: [PmWorkTaskChoiceOption]
    }

    private struct ApprovalPayload: Codable {
        let summary: String?
        let format: String?
        let content: String
    }

    private struct QuestionPayload: Codable {
        let context: String?
    }

    static func decode(type: PmWorkTaskRequestType, from decoder: Decoder) -> PmWorkTaskRequestContent {
        switch type {
        case .send:
            guard let payload = try? PmWorkTaskSendContent(from: decoder) else {
                return .unknown
            }
            return .send(payload)
        case .sendCheck:
            guard let payload = try? PmWorkTaskSendContent(from: decoder) else {
                return .unknown
            }
            return .sendCheck(payload)
        case .question:
            let payload = try? QuestionPayload(from: decoder)
            return .question(context: payload?.context)
        case .result:
            if let choice = try? ChoicePayload(from: decoder) {
                return .choice(summary: choice.summary, options: choice.options)
            }
            if let approval = try? ApprovalPayload(from: decoder) {
                return .approval(
                    summary: approval.summary,
                    format: approval.format ?? "markdown",
                    content: approval.content
                )
            }
            return .unknown
        case .unknown:
            return .unknown
        }
    }

    public init(from decoder: Decoder) throws {
        if let send = try? PmWorkTaskSendContent(from: decoder) {
            self = .send(send)
        } else if let choice = try? ChoicePayload(from: decoder) {
            self = .choice(summary: choice.summary, options: choice.options)
        } else if let approval = try? ApprovalPayload(from: decoder) {
            self = .approval(
                summary: approval.summary,
                format: approval.format ?? "markdown",
                content: approval.content
            )
        } else if let question = try? QuestionPayload(from: decoder) {
            self = .question(context: question.context)
        } else {
            self = .unknown
        }
    }

    public func encode(to encoder: Encoder) throws {
        switch self {
        case .choice(let summary, let options):
            try ChoicePayload(summary: summary, options: options).encode(to: encoder)
        case .approval(let summary, let format, let content):
            try ApprovalPayload(summary: summary, format: format, content: content).encode(to: encoder)
        case .question(let context):
            try QuestionPayload(context: context).encode(to: encoder)
        case .send(let payload), .sendCheck(let payload):
            try payload.encode(to: encoder)
        case .unknown:
            _ = encoder.container(keyedBy: EmptyCodingKey.self)
        }
    }

    private enum EmptyCodingKey: CodingKey {}
}

public struct PmWorkTaskRequestDetail: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let type: PmWorkTaskRequestType
    public let sessionId: String?
    public let title: String
    public let options: [PmWorkTaskOption]
    public let createdAt: String
    public let content: PmWorkTaskRequestContent

    public init(
        id: String,
        type: PmWorkTaskRequestType,
        sessionId: String? = nil,
        title: String,
        options: [PmWorkTaskOption] = [],
        createdAt: String,
        content: PmWorkTaskRequestContent
    ) {
        self.id = id
        self.type = type
        self.sessionId = sessionId
        self.title = title
        self.options = options
        self.createdAt = createdAt
        self.content = content
    }

    private enum CodingKeys: String, CodingKey {
        case id, type, sessionId, title, options, createdAt, content
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        let type = try container.decode(PmWorkTaskRequestType.self, forKey: .type)
        self.type = type
        self.sessionId = try container.decodeIfPresent(String.self, forKey: .sessionId)
        self.title = try container.decode(String.self, forKey: .title)
        self.options = try container.decodeIfPresent([PmWorkTaskOption].self, forKey: .options) ?? []
        self.createdAt = try container.decode(String.self, forKey: .createdAt)
        if container.contains(.content), let contentDecoder = try? container.superDecoder(forKey: .content) {
            self.content = PmWorkTaskRequestContent.decode(type: type, from: contentDecoder)
        } else {
            self.content = .unknown
        }
    }

    public func toApprovalRequest(projectId: String? = nil) -> ApprovalRequest? {
        let cleanId = id.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanId.isEmpty,
              let cleanSessionId = sessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !cleanSessionId.isEmpty else {
            return nil
        }
        let createdDate = ConversationPinOrdering.parseTimestamp(createdAt) ?? Date()
        switch (type, content) {
        case (.send, .send(let send)):
            let hasValidRecipients = send.kind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "x"
                || !send.recipients.isEmpty
            guard hasValidRecipients, !send.body.isEmpty else {
                return nil
            }
            var lines: [String] = []
            lines.append("계정: \(send.accountLabel)")
            if !send.recipients.isEmpty {
                lines.append("받는 곳: \(send.recipients.joined(separator: ", "))")
            }
            if let subject = send.subject, !subject.isEmpty {
                lines.append("제목: \(subject)")
            }
            lines.append(send.body)
            return ApprovalRequest(
                id: cleanId,
                cardId: nil,
                source: .decisionInbox,
                botId: projectId ?? send.botId,
                botName: send.accountLabel,
                runId: cleanSessionId,
                actionId: cleanId,
                actionClass: .writeLocal,
                title: title,
                authorityTool: "work_task.send",
                authorityTarget: cleanSessionId,
                payloadSha256: cleanId,
                botExplanation: lines.joined(separator: "\n"),
                reversible: true,
                tainted: false,
                policyEpoch: 1,
                createdAt: createdDate,
                expiresAt: createdDate.addingTimeInterval(3600),
                sendPreview: send.toOutboundSendPreview(payloadSha256: cleanId),
                inboxSessionId: cleanSessionId,
                inboxRequestId: cleanId,
                inboxKind: "approval"
            )
        case (.result, .approval(let summary, _, let body)):
            let explanation = summary.flatMap { $0.isEmpty ? nil : $0 } ?? body
            return ApprovalRequest(
                id: cleanId,
                cardId: nil,
                source: .decisionInbox,
                botId: projectId ?? "desk",
                botName: "Nara Inbox",
                runId: cleanSessionId,
                actionId: cleanId,
                actionClass: .writeLocal,
                title: title,
                authorityTool: "work_task.result",
                authorityTarget: cleanSessionId,
                payloadSha256: cleanId,
                botExplanation: explanation,
                reversible: true,
                tainted: false,
                policyEpoch: 1,
                createdAt: createdDate,
                expiresAt: createdDate.addingTimeInterval(3600),
                inboxSessionId: cleanSessionId,
                inboxRequestId: cleanId,
                inboxKind: "approval"
            )
        default:
            return nil
        }
    }

    public func choiceAnswerResponse(optionId: String) -> SessionQuestionResponse? {
        guard type == .result else { return nil }
        if case .choice = content {
            let trimmed = optionId.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, options.contains(where: { $0.id == trimmed }) else {
                return nil
            }
            return .answer(["choice": [trimmed]])
        }
        return nil
    }

    public func feedbackAnswerResponse(text: String) -> SessionQuestionResponse? {
        guard type == .result, case .choice = content else { return nil }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        return .answer(["feedback": [trimmed]])
    }

    public func questionAnswerResponse(text: String) -> SessionQuestionResponse? {
        guard type == .question else { return nil }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        return .answer(["answer": [trimmed]])
    }

    public func sendCheckAnswerResponse(sent: Bool) -> SessionQuestionResponse? {
        guard type == .sendCheck else { return nil }
        let value = sent
            ? PmWorkTasksContract.sendConfirmedOptionId
            : PmWorkTasksContract.sendNotSentOptionId
        return .answer(["choice": [value]])
    }
}

public struct PmWorkTaskResult: Codable, Sendable, Equatable, Hashable {
    public let type: PmWorkTaskRequestType
    public let title: String
    public let content: PmWorkTaskRequestContent
    public let choice: PmWorkTaskOption?

    public init(
        type: PmWorkTaskRequestType,
        title: String,
        content: PmWorkTaskRequestContent,
        choice: PmWorkTaskOption? = nil
    ) {
        self.type = type
        self.title = title
        self.content = content
        self.choice = choice
    }

    private enum CodingKeys: String, CodingKey {
        case type, title, content, choice
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let type = try container.decode(PmWorkTaskRequestType.self, forKey: .type)
        self.type = type
        self.title = try container.decode(String.self, forKey: .title)
        self.choice = try container.decodeIfPresent(PmWorkTaskOption.self, forKey: .choice)
        if container.contains(.content), let contentDecoder = try? container.superDecoder(forKey: .content) {
            self.content = PmWorkTaskRequestContent.decode(type: type, from: contentDecoder)
        } else {
            self.content = .unknown
        }
    }
}

public enum PmWorkTaskSkillDeliveryStatus: String, Codable, Sendable, Equatable, Hashable {
    case listed
    case delivered
    case failed
    case unobservable

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = (try? container.decode(String.self))?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = Self(rawValue: raw) ?? .unobservable
    }

    public var labelKo: String {
        switch self {
        case .listed: return "목록만 제공"
        case .delivered: return "전달 확인"
        case .failed: return "전달 실패"
        case .unobservable: return "미확인"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .listed: return .needs
        case .delivered: return .done
        case .failed: return .failed
        case .unobservable: return .idle
        }
    }
}

public enum PmWorkTaskSkillTransport: String, Codable, Sendable, Equatable, Hashable {
    case host
    case stdio
    case stdioConfig = "stdio_config"
    case sandboxedStdio = "sandboxed_stdio"
    case unknown

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = (try? container.decode(String.self))?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = Self(rawValue: raw) ?? .unknown
    }
}

public enum PmWorkTaskSkillDeliveryChannel: String, Codable, Sendable, Equatable, Hashable {
    case stagedPath = "staged_path"
    case inlineBody = "inline_body"
    case mcp

    public init?(wire: String?) {
        let raw = wire?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self.init(rawValue: raw)
    }

    public var labelKo: String {
        switch self {
        case .stagedPath: return "경로"
        case .inlineBody: return "본문"
        case .mcp: return "MCP"
        }
    }
}

public struct PmWorkTaskSkillEvidenceCounts: Codable, Sendable, Equatable, Hashable {
    public let listAllowedCount: Int
    public let listDeniedCount: Int
    public let bodyReadAllowedCount: Int
    public let bodyReadDeniedCount: Int
    public let bodyDeliveredAllowedCount: Int
    public let bodyDeliveredDeniedCount: Int
    public let refReadAllowedCount: Int
    public let refReadDeniedCount: Int
    public let refDeliveredAllowedCount: Int
    public let refDeliveredDeniedCount: Int
    public let otherReadDeniedCount: Int
    public let otherDeliveredDeniedCount: Int
    public let unmatchedDeliveryCount: Int
    public let pendingReadCount: Int

    public init(
        listAllowedCount: Int = 0,
        listDeniedCount: Int = 0,
        bodyReadAllowedCount: Int = 0,
        bodyReadDeniedCount: Int = 0,
        bodyDeliveredAllowedCount: Int = 0,
        bodyDeliveredDeniedCount: Int = 0,
        refReadAllowedCount: Int = 0,
        refReadDeniedCount: Int = 0,
        refDeliveredAllowedCount: Int = 0,
        refDeliveredDeniedCount: Int = 0,
        otherReadDeniedCount: Int = 0,
        otherDeliveredDeniedCount: Int = 0,
        unmatchedDeliveryCount: Int = 0,
        pendingReadCount: Int = 0
    ) {
        self.listAllowedCount = listAllowedCount
        self.listDeniedCount = listDeniedCount
        self.bodyReadAllowedCount = bodyReadAllowedCount
        self.bodyReadDeniedCount = bodyReadDeniedCount
        self.bodyDeliveredAllowedCount = bodyDeliveredAllowedCount
        self.bodyDeliveredDeniedCount = bodyDeliveredDeniedCount
        self.refReadAllowedCount = refReadAllowedCount
        self.refReadDeniedCount = refReadDeniedCount
        self.refDeliveredAllowedCount = refDeliveredAllowedCount
        self.refDeliveredDeniedCount = refDeliveredDeniedCount
        self.otherReadDeniedCount = otherReadDeniedCount
        self.otherDeliveredDeniedCount = otherDeliveredDeniedCount
        self.unmatchedDeliveryCount = unmatchedDeliveryCount
        self.pendingReadCount = pendingReadCount
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.listAllowedCount = try c.decodeIfPresent(Int.self, forKey: .listAllowedCount) ?? 0
        self.listDeniedCount = try c.decodeIfPresent(Int.self, forKey: .listDeniedCount) ?? 0
        self.bodyReadAllowedCount = try c.decodeIfPresent(Int.self, forKey: .bodyReadAllowedCount) ?? 0
        self.bodyReadDeniedCount = try c.decodeIfPresent(Int.self, forKey: .bodyReadDeniedCount) ?? 0
        self.bodyDeliveredAllowedCount = try c.decodeIfPresent(Int.self, forKey: .bodyDeliveredAllowedCount) ?? 0
        self.bodyDeliveredDeniedCount = try c.decodeIfPresent(Int.self, forKey: .bodyDeliveredDeniedCount) ?? 0
        self.refReadAllowedCount = try c.decodeIfPresent(Int.self, forKey: .refReadAllowedCount) ?? 0
        self.refReadDeniedCount = try c.decodeIfPresent(Int.self, forKey: .refReadDeniedCount) ?? 0
        self.refDeliveredAllowedCount = try c.decodeIfPresent(Int.self, forKey: .refDeliveredAllowedCount) ?? 0
        self.refDeliveredDeniedCount = try c.decodeIfPresent(Int.self, forKey: .refDeliveredDeniedCount) ?? 0
        self.otherReadDeniedCount = try c.decodeIfPresent(Int.self, forKey: .otherReadDeniedCount) ?? 0
        self.otherDeliveredDeniedCount = try c.decodeIfPresent(Int.self, forKey: .otherDeliveredDeniedCount) ?? 0
        self.unmatchedDeliveryCount = try c.decodeIfPresent(Int.self, forKey: .unmatchedDeliveryCount) ?? 0
        self.pendingReadCount = try c.decodeIfPresent(Int.self, forKey: .pendingReadCount) ?? 0
    }

    public var failureCount: Int {
        listDeniedCount
            + bodyReadDeniedCount
            + bodyDeliveredDeniedCount
            + refReadDeniedCount
            + refDeliveredDeniedCount
            + otherReadDeniedCount
            + otherDeliveredDeniedCount
            + unmatchedDeliveryCount
    }
}

public struct PmWorkTaskSkillEvidenceEntry: Identifiable, Codable, Sendable, Equatable, Hashable {
    public var id: String { "\(skillId)|\(deliveryChannel?.rawValue ?? "")|\(source ?? "")|\(version ?? "")" }
    public let skillId: String
    public let status: PmWorkTaskSkillDeliveryStatus
    public let bodyStatus: PmWorkTaskSkillDeliveryStatus
    public let referenceStatus: PmWorkTaskSkillDeliveryStatus?
    public let source: String?
    public let version: String?
    public let approvalVersion: Int?
    public let bodyBytes: Int?
    public let bodySha256: String?
    public let referenceBytes: Int?
    public let reason: String?
    public let deliveryChannel: PmWorkTaskSkillDeliveryChannel?
    public let hostRead: Bool
    public let bodyDeliveredToWorker: Bool
    public let workerReadConfirmed: Bool
    public let workerReadStatus: String
    public let missing: Bool
    public let truncated: Bool
    public let unobservable: Bool

    public init(
        skillId: String,
        status: PmWorkTaskSkillDeliveryStatus,
        bodyStatus: PmWorkTaskSkillDeliveryStatus = .unobservable,
        referenceStatus: PmWorkTaskSkillDeliveryStatus? = nil,
        source: String? = nil,
        version: String? = nil,
        approvalVersion: Int? = nil,
        bodyBytes: Int? = nil,
        bodySha256: String? = nil,
        referenceBytes: Int? = nil,
        reason: String? = nil,
        deliveryChannel: PmWorkTaskSkillDeliveryChannel? = nil,
        hostRead: Bool = false,
        bodyDeliveredToWorker: Bool = false,
        workerReadConfirmed: Bool = false,
        workerReadStatus: String = "unobservable",
        missing: Bool = false,
        truncated: Bool = false,
        unobservable: Bool = false
    ) {
        self.skillId = skillId
        self.status = status
        self.bodyStatus = bodyStatus
        self.referenceStatus = referenceStatus
        self.source = source
        self.version = version
        self.approvalVersion = approvalVersion
        self.bodyBytes = bodyBytes
        self.bodySha256 = bodySha256
        self.referenceBytes = referenceBytes
        self.reason = reason
        self.deliveryChannel = deliveryChannel
        self.hostRead = hostRead
        self.bodyDeliveredToWorker = bodyDeliveredToWorker
        self.workerReadConfirmed = workerReadConfirmed
        self.workerReadStatus = workerReadStatus
        self.missing = missing
        self.truncated = truncated
        self.unobservable = unobservable
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.skillId = try c.decode(String.self, forKey: .skillId)
        self.status = try c.decodeIfPresent(PmWorkTaskSkillDeliveryStatus.self, forKey: .status) ?? .unobservable
        self.bodyStatus = try c.decodeIfPresent(PmWorkTaskSkillDeliveryStatus.self, forKey: .bodyStatus) ?? .unobservable
        self.referenceStatus = try c.decodeIfPresent(PmWorkTaskSkillDeliveryStatus.self, forKey: .referenceStatus)
        self.source = try c.decodeIfPresent(String.self, forKey: .source)
        self.version = try c.decodeIfPresent(String.self, forKey: .version)
        self.approvalVersion = try c.decodeIfPresent(Int.self, forKey: .approvalVersion)
        self.bodyBytes = try c.decodeIfPresent(Int.self, forKey: .bodyBytes)
        self.bodySha256 = try c.decodeIfPresent(String.self, forKey: .bodySha256)
        self.referenceBytes = try c.decodeIfPresent(Int.self, forKey: .referenceBytes)
        self.reason = try c.decodeIfPresent(String.self, forKey: .reason)
        let rawChannel = try c.decodeIfPresent(String.self, forKey: .deliveryChannel)
        self.deliveryChannel = PmWorkTaskSkillDeliveryChannel(wire: rawChannel)
        self.hostRead = try c.decodeIfPresent(Bool.self, forKey: .hostRead) ?? false
        self.bodyDeliveredToWorker = try c.decodeIfPresent(Bool.self, forKey: .bodyDeliveredToWorker) ?? false
        self.workerReadConfirmed = try c.decodeIfPresent(Bool.self, forKey: .workerReadConfirmed) ?? false
        self.workerReadStatus = try c.decodeIfPresent(String.self, forKey: .workerReadStatus) ?? "unobservable"
        self.missing = try c.decodeIfPresent(Bool.self, forKey: .missing) ?? false
        self.truncated = try c.decodeIfPresent(Bool.self, forKey: .truncated) ?? false
        self.unobservable = try c.decodeIfPresent(Bool.self, forKey: .unobservable) ?? false
    }
}

public struct PmWorkTaskSkillEvidence: Codable, Sendable, Equatable, Hashable {
    public static let supportedSchema = 1
    public let schema: Int
    public let status: PmWorkTaskSkillDeliveryStatus
    public let reason: String?
    public let attempt: Int
    public let turnId: String?
    public let provider: String
    public let skillTransport: PmWorkTaskSkillTransport
    public let resumed: Bool
    public let compacted: Bool
    public let promptDispatched: Bool
    public let inlineBodiesSent: Bool
    public let promptTruncated: Bool
    public let catalogAttached: Bool
    public let catalogUnobservable: Bool
    public let eventsTruncated: Bool
    public let revoked: Bool
    public let revokedWithPendingReads: Bool
    public let snapshotSha256: String?
    public let projectApprovalVersion: Int?
    public let workerReadConfirmed: Bool
    public let workerReadStatus: String
    public let counts: PmWorkTaskSkillEvidenceCounts
    public let skills: [PmWorkTaskSkillEvidenceEntry]

    public init(
        schema: Int = 1,
        status: PmWorkTaskSkillDeliveryStatus = .unobservable,
        reason: String? = nil,
        attempt: Int = 1,
        turnId: String? = nil,
        provider: String = "unknown",
        skillTransport: PmWorkTaskSkillTransport = .unknown,
        resumed: Bool = false,
        compacted: Bool = false,
        promptDispatched: Bool = false,
        inlineBodiesSent: Bool = false,
        promptTruncated: Bool = false,
        catalogAttached: Bool = false,
        catalogUnobservable: Bool = false,
        eventsTruncated: Bool = false,
        revoked: Bool = false,
        revokedWithPendingReads: Bool = false,
        snapshotSha256: String? = nil,
        projectApprovalVersion: Int? = nil,
        workerReadConfirmed: Bool = false,
        workerReadStatus: String = "unobservable",
        counts: PmWorkTaskSkillEvidenceCounts = PmWorkTaskSkillEvidenceCounts(),
        skills: [PmWorkTaskSkillEvidenceEntry] = []
    ) {
        self.schema = schema
        self.status = status
        self.reason = reason
        self.attempt = attempt
        self.turnId = turnId
        self.provider = provider
        self.skillTransport = skillTransport
        self.resumed = resumed
        self.compacted = compacted
        self.promptDispatched = promptDispatched
        self.inlineBodiesSent = inlineBodiesSent
        self.promptTruncated = promptTruncated
        self.catalogAttached = catalogAttached
        self.catalogUnobservable = catalogUnobservable
        self.eventsTruncated = eventsTruncated
        self.revoked = revoked
        self.revokedWithPendingReads = revokedWithPendingReads
        self.snapshotSha256 = snapshotSha256
        self.projectApprovalVersion = projectApprovalVersion
        self.workerReadConfirmed = workerReadConfirmed
        self.workerReadStatus = workerReadStatus
        self.counts = counts
        self.skills = skills
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedSchema = try c.decode(Int.self, forKey: .schema)
        guard decodedSchema == Self.supportedSchema else {
            throw DecodingError.dataCorruptedError(
                forKey: .schema,
                in: c,
                debugDescription: "Unsupported skillEvidence schema: \(decodedSchema)"
            )
        }
        let rawStatus = try c.decode(String.self, forKey: .status)
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard let decodedStatus = PmWorkTaskSkillDeliveryStatus(rawValue: rawStatus) else {
            throw DecodingError.dataCorruptedError(
                forKey: .status,
                in: c,
                debugDescription: "Unsupported skillEvidence status: \(rawStatus)"
            )
        }
        let decodedAttempt = try c.decode(Int.self, forKey: .attempt)
        guard decodedAttempt >= 1 else {
            throw DecodingError.dataCorruptedError(
                forKey: .attempt,
                in: c,
                debugDescription: "Invalid skillEvidence attempt: \(decodedAttempt)"
            )
        }
        let decodedProvider = try c.decode(String.self, forKey: .provider)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !decodedProvider.isEmpty else {
            throw DecodingError.dataCorruptedError(
                forKey: .provider,
                in: c,
                debugDescription: "Empty skillEvidence provider"
            )
        }
        self.schema = decodedSchema
        self.status = decodedStatus
        self.reason = try c.decodeIfPresent(String.self, forKey: .reason)
        self.attempt = decodedAttempt
        self.turnId = try c.decodeIfPresent(String.self, forKey: .turnId)
        self.provider = decodedProvider
        self.skillTransport = try c.decodeIfPresent(PmWorkTaskSkillTransport.self, forKey: .skillTransport) ?? .unknown
        self.resumed = try c.decodeIfPresent(Bool.self, forKey: .resumed) ?? false
        self.compacted = try c.decodeIfPresent(Bool.self, forKey: .compacted) ?? false
        self.promptDispatched = try c.decodeIfPresent(Bool.self, forKey: .promptDispatched) ?? false
        self.inlineBodiesSent = try c.decodeIfPresent(Bool.self, forKey: .inlineBodiesSent) ?? false
        self.promptTruncated = try c.decodeIfPresent(Bool.self, forKey: .promptTruncated) ?? false
        self.catalogAttached = try c.decodeIfPresent(Bool.self, forKey: .catalogAttached) ?? false
        self.catalogUnobservable = try c.decodeIfPresent(Bool.self, forKey: .catalogUnobservable) ?? false
        self.eventsTruncated = try c.decodeIfPresent(Bool.self, forKey: .eventsTruncated) ?? false
        self.revoked = try c.decodeIfPresent(Bool.self, forKey: .revoked) ?? false
        self.revokedWithPendingReads = try c.decodeIfPresent(Bool.self, forKey: .revokedWithPendingReads) ?? false
        self.snapshotSha256 = try c.decodeIfPresent(String.self, forKey: .snapshotSha256)
        self.projectApprovalVersion = try c.decodeIfPresent(Int.self, forKey: .projectApprovalVersion)
        self.workerReadConfirmed = try c.decodeIfPresent(Bool.self, forKey: .workerReadConfirmed) ?? false
        self.workerReadStatus = try c.decodeIfPresent(String.self, forKey: .workerReadStatus) ?? "unobservable"
        self.counts = try c.decodeIfPresent(PmWorkTaskSkillEvidenceCounts.self, forKey: .counts) ?? PmWorkTaskSkillEvidenceCounts()
        self.skills = try c.decodeIfPresent([PmWorkTaskSkillEvidenceEntry].self, forKey: .skills) ?? []
    }

    public var isSelectiveUnsupported: Bool {
        reason == "skill_transport_unsupported" || reason == "skill_mcp_v2_unsupported"
    }

    public var isContradictory: Bool {
        guard status == .delivered || status == .listed else { return false }
        let hasFailedOrMissingSkill = skills.contains {
            $0.missing || $0.status == .failed || $0.bodyStatus == .failed || $0.referenceStatus == .failed
        }
        return hasFailedOrMissingSkill || counts.failureCount > 0
    }

    public static func scoped(
        _ evidence: PmWorkTaskSkillEvidence?,
        expectedAttempt: Int,
        expectedSessionId: String?,
        completion: PmWorkTaskCompletion?,
        scopeMatches: Bool,
        connectionStale: Bool
    ) -> PmWorkTaskSkillEvidence? {
        guard let evidence,
              !evidence.isContradictory,
              scopeMatches,
              !connectionStale,
              completion != .checks,
              let sid = expectedSessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !sid.isEmpty,
              evidence.attempt == expectedAttempt else {
            return nil
        }
        return evidence
    }

    public static func sourceLabelKo(_ source: String) -> String {
        switch source {
        case "embedded_reviewed": return "내장"
        case "local_project": return "프로젝트"
        case "local_user": return "사용자"
        case "local_shared_project": return "프로젝트 공유"
        case "local_data_dir": return "앱 저장소"
        case "local_cross_provider_project": return "프로젝트 공용"
        case "project_approved": return "프로젝트 승인"
        default: return source
        }
    }

    public static func unobservableNoteKo(_ reason: String?) -> String {
        switch reason {
        case "skill_mcp_unattended_restricted", "skill_mcp_unattended_rejected":
            return "이 작업은 자동 실행 중에 스킬 목록을 열 수 없어요."
        case "skill_transport_unsupported", "skill_mcp_v2_unsupported":
            return "이 실행 환경은 선택형 스킬을 지원하지 않아요."
        case "skill_mcp_disabled", "auto_skills_disabled":
            return "선택형 스킬 조회가 꺼져 있어요."
        case "skill_mcp_no_tools":
            return "도구를 쓰지 않는 작업이라 스킬 목록을 열지 않았어요."
        case "skill_mcp_permission_missing":
            return "권한을 확인하지 못해 스킬 목록을 열지 않았어요."
        case "skill_mcp_v2_prepare_failed", "catalog_unavailable":
            return "스킬 목록을 준비하지 못했어요."
        case "catalog_not_attached":
            return "이 시도에는 스킬 목록을 연결하지 않았어요."
        case "turn_cancelled":
            return "전달을 확인하기 전에 작업이 멈췄어요."
        default:
            return "스킬 전달 여부를 확인할 수 없어요."
        }
    }
}

public struct PmWorkTaskAttempt: Codable, Sendable, Equatable, Hashable {
    public let attempt: Int
    public let sessionId: String?
    public let status: PmWorkTaskStatus
    public let reason: String?
    public let startedAt: String?
    public let endedAt: String?
    public let skillEvidence: PmWorkTaskSkillEvidence?

    public init(
        attempt: Int,
        sessionId: String? = nil,
        status: PmWorkTaskStatus,
        reason: String? = nil,
        startedAt: String? = nil,
        endedAt: String? = nil,
        skillEvidence: PmWorkTaskSkillEvidence? = nil
    ) {
        self.attempt = attempt
        self.sessionId = sessionId
        self.status = status
        self.reason = reason
        self.startedAt = startedAt
        self.endedAt = endedAt
        self.skillEvidence = skillEvidence
    }

    private enum CodingKeys: String, CodingKey {
        case attempt, sessionId, status, reason, startedAt, endedAt, skillEvidence
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.attempt = try container.decode(Int.self, forKey: .attempt)
        self.sessionId = try container.decodeIfPresent(String.self, forKey: .sessionId)
        self.status = try container.decode(PmWorkTaskStatus.self, forKey: .status)
        self.reason = try container.decodeIfPresent(String.self, forKey: .reason)
        self.startedAt = try container.decodeIfPresent(String.self, forKey: .startedAt)
        self.endedAt = try container.decodeIfPresent(String.self, forKey: .endedAt)
        self.skillEvidence = try? container.decodeIfPresent(PmWorkTaskSkillEvidence.self, forKey: .skillEvidence)
    }
}

public struct PmWorkTask: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let ref: String?
    public let batchId: String?
    public let kind: String?
    public let title: String
    public let status: PmWorkTaskStatus
    public let reason: String?
    public let activity: String?
    public let completion: PmWorkTaskCompletion?
    public let waitingFor: [PmWorkTaskDependency]
    public let todo: PmWorkTaskTodoProgress?
    public let provider: String?
    public let model: String?
    public let effort: String?
    public let attempt: Int?
    public let sessionId: String?
    public let runId: String?
    public let changedFiles: Int?
    public let startedAt: String?
    public let endedAt: String?
    public let elapsedMs: Int64?
    public let canPause: Bool
    public let canResume: Bool
    public let parentArchived: Bool?
    public let request: PmWorkTaskRequestRef?
    public let children: PmWorkTaskChildrenCounts?
    public let team: PmWorkTaskTeamSummary?
    public let unobserved: [String]
    public let unblock: PmWorkTaskUnblockTarget?
    public let skillEvidence: PmWorkTaskSkillEvidence?

    public init(
        id: String,
        ref: String? = nil,
        batchId: String? = nil,
        kind: String? = nil,
        title: String,
        status: PmWorkTaskStatus,
        reason: String? = nil,
        activity: String? = nil,
        completion: PmWorkTaskCompletion? = nil,
        waitingFor: [PmWorkTaskDependency] = [],
        todo: PmWorkTaskTodoProgress? = nil,
        provider: String? = nil,
        model: String? = nil,
        effort: String? = nil,
        attempt: Int? = nil,
        sessionId: String? = nil,
        runId: String? = nil,
        changedFiles: Int? = nil,
        startedAt: String? = nil,
        endedAt: String? = nil,
        elapsedMs: Int64? = nil,
        canPause: Bool = false,
        canResume: Bool = false,
        parentArchived: Bool? = nil,
        request: PmWorkTaskRequestRef? = nil,
        children: PmWorkTaskChildrenCounts? = nil,
        team: PmWorkTaskTeamSummary? = nil,
        unobserved: [String] = [],
        unblock: PmWorkTaskUnblockTarget? = nil,
        skillEvidence: PmWorkTaskSkillEvidence? = nil
    ) {
        self.id = id
        self.ref = ref
        self.batchId = batchId
        self.kind = kind
        self.title = title
        self.status = status
        self.reason = reason
        self.activity = activity
        self.completion = completion
        self.waitingFor = waitingFor
        self.todo = todo
        self.provider = provider
        self.model = model
        self.effort = effort
        self.attempt = attempt
        self.sessionId = sessionId
        self.runId = runId
        self.changedFiles = changedFiles
        self.startedAt = startedAt
        self.endedAt = endedAt
        self.elapsedMs = elapsedMs
        self.canPause = canPause
        self.canResume = canResume
        self.parentArchived = parentArchived
        self.request = request
        self.children = children
        self.team = team
        self.unobserved = unobserved
        self.unblock = unblock
        self.skillEvidence = skillEvidence
    }

    private enum CodingKeys: String, CodingKey {
        case id, ref, batchId, kind, title, status, reason, activity, completion, waitingFor, todo
        case provider, model, effort, attempt, sessionId, runId, changedFiles
        case startedAt, endedAt, elapsedMs, canPause, canResume, parentArchived, request
        case children, team, unobserved, unblock, skillEvidence
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(String.self, forKey: .id)
        self.ref = try container.decodeIfPresent(String.self, forKey: .ref)
        self.batchId = try container.decodeIfPresent(String.self, forKey: .batchId)
        self.kind = try container.decodeIfPresent(String.self, forKey: .kind)
        self.title = try container.decode(String.self, forKey: .title)
        self.status = try container.decode(PmWorkTaskStatus.self, forKey: .status)
        self.reason = try container.decodeIfPresent(String.self, forKey: .reason)
        self.activity = try container.decodeIfPresent(String.self, forKey: .activity)
        self.completion = try container.decodeIfPresent(PmWorkTaskCompletion.self, forKey: .completion)
        self.waitingFor = try container.decodeIfPresent([PmWorkTaskDependency].self, forKey: .waitingFor) ?? []
        self.todo = try container.decodeIfPresent(PmWorkTaskTodoProgress.self, forKey: .todo)
        self.provider = try container.decodeIfPresent(String.self, forKey: .provider)
        self.model = try container.decodeIfPresent(String.self, forKey: .model)
        self.effort = try container.decodeIfPresent(String.self, forKey: .effort)
        self.attempt = try container.decodeIfPresent(Int.self, forKey: .attempt)
        self.sessionId = try container.decodeIfPresent(String.self, forKey: .sessionId)
        self.runId = try container.decodeIfPresent(String.self, forKey: .runId)
        self.changedFiles = try container.decodeIfPresent(Int.self, forKey: .changedFiles)
        self.startedAt = try container.decodeIfPresent(String.self, forKey: .startedAt)
        self.endedAt = try container.decodeIfPresent(String.self, forKey: .endedAt)
        self.elapsedMs = try container.decodeIfPresent(Int64.self, forKey: .elapsedMs)
        self.canPause = try container.decodeIfPresent(Bool.self, forKey: .canPause) ?? false
        self.canResume = try container.decodeIfPresent(Bool.self, forKey: .canResume) ?? false
        self.parentArchived = try container.decodeIfPresent(Bool.self, forKey: .parentArchived)
        self.request = try container.decodeIfPresent(PmWorkTaskRequestRef.self, forKey: .request)
        self.children = try container.decodeIfPresent(PmWorkTaskChildrenCounts.self, forKey: .children)
        self.team = try container.decodeIfPresent(PmWorkTaskTeamSummary.self, forKey: .team)
        self.unobserved = try container.decodeIfPresent([String].self, forKey: .unobserved) ?? []
        self.unblock = try container.decodeIfPresent(PmWorkTaskUnblockTarget.self, forKey: .unblock)
        self.skillEvidence = try? container.decodeIfPresent(PmWorkTaskSkillEvidence.self, forKey: .skillEvidence)
    }

    public var isChildrenUnobserved: Bool {
        unobserved.contains("children")
    }

    public var hasTeamInfo: Bool {
        team != nil || (children?.total ?? 0) > 0 || isChildrenUnobserved
    }

    public var emptyTasksSummaryKo: String {
        if let team {
            if team.hasUnconfirmedFinish(children: children) {
                return "개별 작업 목록 없이 PM 팀 상태를 확인할 수 없어요."
            }
            switch team.state {
            case .stopped:
                return "개별 작업 목록 없이 PM 팀이 멈춰 있어요."
            case .finished:
                return "개별 작업 목록 없이 PM 팀 작업이 끝났어요."
            case .stopping:
                return "개별 작업 목록 없이 PM 팀이 멈추고 있어요."
            case .running:
                return "개별 작업 목록 없이 PM 팀이 동작하고 있어요."
            case .unknown:
                return "개별 작업 목록 없이 PM 팀 상태를 확인할 수 없어요."
            }
        }
        return "개별 작업 목록 없이 PM 팀 상태를 확인하고 있어요."
    }

    public var isChangedFilesUnobserved: Bool {
        unobserved.contains("changedFiles")
    }

    public var isTodoUnobserved: Bool {
        unobserved.contains("todo")
    }

    public var completionLabelKo: String? {
        guard let completion else { return nil }
        switch completion {
        case .checks: return "코드 검사 (run.done)"
        case .humanChoice: return "사람 선택"
        case .humanApproval: return "사람 승인"
        case .unknown: return nil
        }
    }

    public var isUnfinished: Bool {
        let rawStatus = status.rawValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let finishedStatuses: Set<String> = [
            "done", "not_started", "completed", "cancelled", "canceled", "rejected", "withdrawn",
        ]
        if finishedStatuses.contains(rawStatus) {
            return false
        }
        if let rawReason = reason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           ["withdrawn", "start_failed", "run_failed", "cancelled"].contains(rawReason) {
            return false
        }
        return true
    }

    public var statusLabelKo: String {
        status.labelKo
    }

    public var scopeKey: String {
        "\(id)|\(batchId ?? "")|\(attempt ?? 0)|\(sessionId ?? "")|\(status.rawValue)"
    }

    public var continueBlockedReasonKo: String? {
        if canResume {
            return nil
        }
        if status == .needsReview {
            return "먼저 확인 요청에 답해야 이어 할 수 있어요."
        }
        if !waitingFor.isEmpty {
            return "선행 작업이 끝난 뒤 이어 할 수 있어요."
        }
        return "지금은 이어 할 수 없는 상태예요."
    }
}

public enum PmWorkTaskTextSanitizer {
    private static let unixPathRoots: Set<String> = [
        "Users", "home", "tmp", "var", "etc", "opt", "private", "Volumes",
        "root", "usr", "srv", "mnt", "workspace", "workspaces", "Applications",
        "Library", "data", "storage", "sdcard", "System", "run"
    ]
    private static let pathTrailingStopwords: Set<String> = [
        "and", "or", "to", "from", "in", "with", "for", "by", "at", "on", "of",
        "is", "was", "are", "be", "not", "no", "if", "as", "than", "then",
        "because", "failed", "error", "ok", "done", "after", "before", "into",
        "via", "but", "so", "the", "a", "an"
    ]
    private static let pathKoreanBreakTokens: Set<String> = [
        "후", "전", "및", "또는", "와", "과", "을", "를", "이", "가", "은", "는",
        "에서", "으로", "로", "의", "확인", "열기", "진행", "완료", "실패", "오류"
    ]
    private static let koreanParticleSuffixes: [String] = [
        "에서", "으로", "까지", "부터", "처럼", "에게", "보다",
        "을", "를", "이", "가", "은", "는", "의", "에", "로", "와", "과", "도", "만"
    ]

    public static func sanitize(_ raw: String) -> String {
        guard !raw.isEmpty else { return raw }
        let secretRedacted = replaceRegex(
            in: raw,
            pattern: #"\b(?:sk-[A-Za-z0-9_-]{12,}|ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|Bearer\s+[A-Za-z0-9._-]{16,})\b"#,
            replacement: "[비밀 숨김]"
        )
        let pathRedacted = redactLocalPaths(secretRedacted)
        return replaceRegex(
            in: pathRedacted,
            pattern: #"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"#,
            replacement: "[계정 숨김]"
        )
    }

    private static func replaceRegex(in text: String, pattern: String, replacement: String) -> String {
        guard let regex = try? NSRegularExpression(pattern: pattern) else { return text }
        let range = NSRange(text.startIndex..<text.endIndex, in: text)
        return regex.stringByReplacingMatches(in: text, range: range, withTemplate: replacement)
    }

    private static func isUnixBoundaryChar(_ ch: Character) -> Bool {
        ch.isLetter || ch.isNumber || ch == "_" || ch == "." || ch == "/" || ch == "-"
    }

    private static func isWinBoundaryChar(_ ch: Character) -> Bool {
        ch.isLetter || ch.isNumber || ch == "_"
    }

    private static func isPathDelimiterChar(_ ch: Character, sep: Character) -> Bool {
        ch.isWhitespace
            || ch == sep
            || ch == "\""
            || ch == "'"
            || ch == "`"
            || ch == ")"
            || ch == "]"
            || ch == "|"
            || ch == ","
            || ch == ";"
            || ch == ":"
            || ch == "<"
            || ch == ">"
    }

    private static func fileExtensionEndOffset(in token: String) -> Int? {
        let chars = Array(token)
        guard let dot = chars.lastIndex(of: "."), dot > 0 else { return nil }
        let extStart = dot + 1
        guard extStart < chars.count else { return nil }
        let firstExt = chars[extStart]
        guard firstExt.isASCII && firstExt.isLetter else { return nil }
        var extEnd = extStart
        while extEnd < chars.count && extEnd - extStart < 8 {
            let ch = chars[extEnd]
            if ch.isASCII && (ch.isLetter || ch.isNumber) {
                extEnd += 1
            } else {
                break
            }
        }
        guard extEnd > extStart else { return nil }
        if extEnd == chars.count {
            return chars.count
        }
        let remainder = String(chars[extEnd...])
        if koreanParticleSuffixes.contains(remainder) {
            return extEnd
        }
        return nil
    }

    private static func matchesFileExtension(_ token: String) -> Bool {
        fileExtensionEndOffset(in: token) != nil
    }

    private static func matchesAsciiFilenameToken(_ token: String) -> Bool {
        guard !token.isEmpty else { return false }
        let chars = Array(token)
        var i = 0
        while i < chars.count {
            let ch = chars[i]
            if ch == "(" {
                var j = i + 1
                var foundClose = false
                while j < chars.count && j - i <= 25 {
                    let inner = chars[j]
                    if inner == ")" && j > i + 1 {
                        foundClose = true
                        i = j + 1
                        break
                    }
                    if inner == "\r" || inner == "\n" || inner == "/" || inner == "\\" || inner == "(" {
                        return false
                    }
                    j += 1
                }
                if !foundClose { return false }
                continue
            }
            if ch.isASCII && (ch.isLetter || ch.isNumber || ch == "." || ch == "_" || ch == "-") {
                i += 1
                continue
            }
            return false
        }
        return true
    }

    private static func scanPathTokenEnd(_ chars: [Character], pos: Int, sep: Character) -> Int {
        var i = pos
        while i < chars.count {
            let ch = chars[i]
            if ch == "(" {
                let closeLimit = min(chars.count, i + 26)
                var closeIdx = -1
                var j = i + 1
                while j < closeLimit {
                    let inner = chars[j]
                    if inner == ")" && j > i + 1 {
                        closeIdx = j
                        break
                    }
                    if inner == "\r" || inner == "\n" || inner == sep || inner == "(" {
                        break
                    }
                    j += 1
                }
                if closeIdx > i {
                    i = closeIdx + 1
                    continue
                }
                break
            }
            if isPathDelimiterChar(ch, sep: sep) {
                break
            }
            i += 1
        }
        return i
    }

    private static func isNumericRatioAcrossSep(_ chars: [Character], token: String, sepIdx: Int, sep: Character) -> Bool {
        guard !token.isEmpty, token.allSatisfy(\.isNumber) else { return false }
        let afterStart = sepIdx + 1
        let afterEnd = scanPathTokenEnd(chars, pos: afterStart, sep: sep)
        guard afterEnd > afterStart else { return false }
        return chars[afterStart..<afterEnd].allSatisfy(\.isNumber)
    }

    private static func segmentAfterSepLooksLikePath(
        _ chars: [Character],
        sepIdx: Int,
        sep: Character,
        requireExtension: Bool = false,
        depth: Int = 0
    ) -> Bool {
        guard depth < 4 else { return false }
        var cursor = sepIdx + 1
        var words = 0
        while words < 4 && cursor < chars.count {
            let tokEnd = scanPathTokenEnd(chars, pos: cursor, sep: sep)
            guard tokEnd > cursor else { return false }
            let token = String(chars[cursor..<tokEnd])
            if words > 0 && pathKoreanBreakTokens.contains(token) {
                return false
            }
            if fileExtensionEndOffset(in: token) != nil {
                return true
            }
            if tokEnd < chars.count && chars[tokEnd] == sep {
                if !requireExtension {
                    return true
                }
                return segmentAfterSepLooksLikePath(
                    chars,
                    sepIdx: tokEnd,
                    sep: sep,
                    requireExtension: true,
                    depth: depth + 1
                )
            }
            guard tokEnd < chars.count && (chars[tokEnd] == " " || chars[tokEnd] == "\t") else {
                return false
            }
            var nextStart = tokEnd
            while nextStart < chars.count && (chars[nextStart] == " " || chars[nextStart] == "\t") {
                nextStart += 1
            }
            cursor = nextStart
            words += 1
        }
        return false
    }

    private static func scanLocalPathBody(
        _ chars: [Character],
        bodyStart: Int,
        sep: Character,
        closingQuote: Character? = nil
    ) -> Int {
        if let quote = closingQuote {
            var q = bodyStart
            var limit = min(chars.count, bodyStart + 240)
            while q < limit {
                if chars[q] == "\r" || chars[q] == "\n" {
                    limit = q
                    break
                }
                if chars[q] == quote {
                    let quotedSlice = Array(chars[bodyStart..<q])
                    if !quotedSlice.isEmpty && !quotedContainsProseAfterExtension(quotedSlice, sep: sep) {
                        return q
                    }
                    break
                }
                q += 1
            }
        }
        var segStart = bodyStart
        var lastCommitted = -1
        while segStart < chars.count {
            let firstEnd = scanPathTokenEnd(chars, pos: segStart, sep: sep)
            if firstEnd <= segStart { break }
            let firstToken = String(chars[segStart..<firstEnd])
            if firstEnd < chars.count && chars[firstEnd] == sep {
                lastCommitted = firstEnd
                segStart = firstEnd + 1
                continue
            }
            let firstExtOffset = fileExtensionEndOffset(in: firstToken)
            let firstHasExtension = firstExtOffset != nil
            lastCommitted = firstExtOffset.map { segStart + $0 } ?? firstEnd

            var foundDirSep = -1
            if firstExtOffset == nil || firstExtOffset == firstToken.count {
                var dirCursor = firstEnd
                var dirWords = 0
                while dirWords < 4 && dirCursor < chars.count && (chars[dirCursor] == " " || chars[dirCursor] == "\t") {
                    var nextStart = dirCursor
                    while nextStart < chars.count && (chars[nextStart] == " " || chars[nextStart] == "\t") {
                        nextStart += 1
                    }
                    let nextEnd = scanPathTokenEnd(chars, pos: nextStart, sep: sep)
                    if nextEnd <= nextStart { break }
                    let token = String(chars[nextStart..<nextEnd])
                    if firstHasExtension {
                        if pathKoreanBreakTokens.contains(token)
                            || pathTrailingStopwords.contains(token.lowercased()) {
                            break
                        }
                    }
                    if nextEnd < chars.count && chars[nextEnd] == sep {
                        if isNumericRatioAcrossSep(chars, token: token, sepIdx: nextEnd, sep: sep) {
                            break
                        }
                        if firstHasExtension {
                            if segmentAfterSepLooksLikePath(chars, sepIdx: nextEnd, sep: sep, requireExtension: true) {
                                foundDirSep = nextEnd
                            }
                        } else if segmentAfterSepLooksLikePath(chars, sepIdx: nextEnd, sep: sep)
                            || !pathKoreanBreakTokens.contains(token) {
                            foundDirSep = nextEnd
                        }
                        break
                    }
                    dirCursor = nextEnd
                    dirWords += 1
                }
            }
            if foundDirSep >= 0 {
                lastCommitted = foundDirSep
                segStart = foundDirSep + 1
                continue
            }
            if firstHasExtension {
                return lastCommitted
            }

            var cursor = firstEnd
            var extEnd = -1
            var asciiTailEnd = -1
            var asciiChainOpen = matchesAsciiFilenameToken(firstToken)
            var words = 0
            while words < 4 && cursor < chars.count && (chars[cursor] == " " || chars[cursor] == "\t") {
                var nextStart = cursor
                while nextStart < chars.count && (chars[nextStart] == " " || chars[nextStart] == "\t") {
                    nextStart += 1
                }
                let nextEnd = scanPathTokenEnd(chars, pos: nextStart, sep: sep)
                if nextEnd <= nextStart { break }
                let token = String(chars[nextStart..<nextEnd])
                if pathKoreanBreakTokens.contains(token) {
                    break
                }
                if let extOffset = fileExtensionEndOffset(in: token) {
                    extEnd = nextStart + extOffset
                    break
                }
                if asciiChainOpen
                    && matchesAsciiFilenameToken(token)
                    && !pathTrailingStopwords.contains(token.lowercased())
                    && !token.allSatisfy(\.isNumber) {
                    asciiTailEnd = nextEnd
                } else {
                    asciiChainOpen = false
                }
                cursor = nextEnd
                words += 1
            }
            if extEnd > lastCommitted { return extEnd }
            if asciiTailEnd > lastCommitted { return asciiTailEnd }
            return lastCommitted
        }
        return lastCommitted
    }

    private static func quotedContainsProseAfterExtension(_ chars: [Character], sep: Character) -> Bool {
        var idx = 0
        while idx < chars.count {
            let tokenEnd = scanPathTokenEnd(chars, pos: idx, sep: sep)
            if tokenEnd <= idx {
                idx += 1
                continue
            }
            let token = String(chars[idx..<tokenEnd])
            if fileExtensionEndOffset(in: token) != nil && tokenEnd < chars.count && chars[tokenEnd] == " " {
                var tail = tokenEnd
                while tail < chars.count && chars[tail] == " " { tail += 1 }
                if tail < chars.count && !chars[tail...].contains(sep) {
                    var tailHasExtension = false
                    var probe = tail
                    while probe < chars.count {
                        let probeEnd = scanPathTokenEnd(chars, pos: probe, sep: sep)
                        if probeEnd > probe {
                            let probeToken = String(chars[probe..<probeEnd])
                            if fileExtensionEndOffset(in: probeToken) != nil {
                                tailHasExtension = true
                                break
                            }
                            probe = probeEnd + 1
                        } else {
                            probe += 1
                        }
                    }
                    if !tailHasExtension {
                        return true
                    }
                }
            }
            idx = tokenEnd + 1
        }
        return false
    }

    private static func matchesFileUrlPrefix(_ chars: [Character], at i: Int) -> Bool {
        guard i + 7 <= chars.count else { return false }
        let expected: [Character] = ["f", "i", "l", "e", ":", "/", "/"]
        for offset in 0..<7 {
            if chars[i + offset].lowercased() != String(expected[offset]) {
                return false
            }
        }
        return true
    }

    private static func matchLocalPathEnd(_ chars: [Character], at i: Int) -> Int {
        let openingQuote: Character? = {
            guard i > 0 else { return nil }
            let prev = chars[i - 1]
            return (prev == "\"" || prev == "'" || prev == "`") ? prev : nil
        }()
        if matchesFileUrlPrefix(chars, at: i) {
            var bodyStart = i + 7
            if bodyStart < chars.count && chars[bodyStart] == "/" {
                bodyStart += 1
            }
            if bodyStart + 2 < chars.count
                && chars[bodyStart].isASCII && chars[bodyStart].isLetter
                && chars[bodyStart + 1] == ":"
                && chars[bodyStart + 2] == "/" {
                bodyStart += 3
            }
            return scanLocalPathBody(chars, bodyStart: bodyStart, sep: "/", closingQuote: openingQuote)
        }
        if i + 2 < chars.count
            && chars[i].isASCII && chars[i].isLetter
            && chars[i + 1] == ":"
            && (chars[i + 2] == "\\" || chars[i + 2] == "/")
            && (i == 0 || !isWinBoundaryChar(chars[i - 1])) {
            return scanLocalPathBody(chars, bodyStart: i + 3, sep: chars[i + 2], closingQuote: openingQuote)
        }
        if i + 1 < chars.count
            && chars[i] == "~"
            && chars[i + 1] == "/"
            && (i == 0 || !isUnixBoundaryChar(chars[i - 1])) {
            return scanLocalPathBody(chars, bodyStart: i + 2, sep: "/", closingQuote: openingQuote)
        }
        if chars[i] == "/" && (i == 0 || !isUnixBoundaryChar(chars[i - 1])) {
            var slashAfterRoot = i + 1
            while slashAfterRoot < chars.count && chars[slashAfterRoot] != "/" {
                slashAfterRoot += 1
            }
            if slashAfterRoot < chars.count && slashAfterRoot > i + 1 {
                let rootName = String(chars[(i + 1)..<slashAfterRoot])
                if unixPathRoots.contains(rootName) {
                    return scanLocalPathBody(chars, bodyStart: slashAfterRoot + 1, sep: "/", closingQuote: openingQuote)
                }
            }
        }
        return -1
    }

    private static func redactLocalPaths(_ raw: String) -> String {
        let chars = Array(raw)
        var out = ""
        out.reserveCapacity(raw.count)
        var i = 0
        while i < chars.count {
            let pathEnd = matchLocalPathEnd(chars, at: i)
            if pathEnd > i {
                out.append("[경로 숨김]")
                i = pathEnd
            } else {
                out.append(chars[i])
                i += 1
            }
        }
        return out
    }
}

public enum PmWorkTaskResultBucket: String, Sendable, Equatable, Hashable {
    case succeeded
    case failed
    case deferred
    case missing

    public var labelKo: String {
        switch self {
        case .succeeded: return "완료"
        case .failed: return "실패"
        case .deferred: return "보류"
        case .missing: return "누락"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .succeeded: return .done
        case .failed: return .failed
        case .deferred: return .idle
        case .missing: return .needs
        }
    }
}

public enum PmWorkTaskResultVerification: String, Sendable, Equatable, Hashable {
    case pending
    case failed
    case present
    case missing

    public static func resolve(task: PmWorkTask, detail: PmWorkTaskDetail?) -> PmWorkTaskResultVerification {
        guard let detail, detail.task.scopeKey == task.scopeKey else {
            return .pending
        }
        return detail.isResultMissing(for: task) ? .missing : .present
    }
}

public struct PmWorkTasksResultsSummary: Sendable, Equatable, Hashable {
    public let succeeded: Int
    public let failed: Int
    public let deferred: Int
    public let missing: Int

    public init(succeeded: Int = 0, failed: Int = 0, deferred: Int = 0, missing: Int = 0) {
        self.succeeded = succeeded
        self.failed = failed
        self.deferred = deferred
        self.missing = missing
    }

    public var total: Int {
        succeeded + failed + deferred + missing
    }

    public var allComplete: Bool {
        total > 0 && succeeded == total && failed == 0 && deferred == 0 && missing == 0
    }
}

public struct PmWorkTaskEvidenceSummary: Sendable, Equatable, Hashable {
    public let bucket: PmWorkTaskResultBucket
    public let outcomeLabelKo: String
    public let nextActionKo: String
}

public enum PmWorkTasksResultPlanner {
    public static func splitApprovedPlans(_ tasks: [PmWorkTask]) -> (current: [PmWorkTask], earlier: [PmWorkTask]) {
        let approved = tasks.filter { $0.status != .notStarted }
        guard !approved.isEmpty else {
            return ([], [])
        }
        guard let latestBatchId = approved.last?.batchId else {
            return (approved, [])
        }
        let current = approved.filter { $0.batchId == latestBatchId }
        let earlier = approved.filter { $0.batchId != latestBatchId }
        return (current, earlier)
    }

    public static func summarize(
        _ tasks: [PmWorkTask],
        verification: (PmWorkTask) -> PmWorkTaskResultVerification = { _ in .present }
    ) -> PmWorkTasksResultsSummary {
        var succeeded = 0
        var failed = 0
        var deferred = 0
        var missing = 0
        for task in tasks {
            switch task.resultBucket(verification: verification(task)) {
            case .succeeded: succeeded += 1
            case .failed: failed += 1
            case .deferred: deferred += 1
            case .missing: missing += 1
            }
        }
        return PmWorkTasksResultsSummary(
            succeeded: succeeded,
            failed: failed,
            deferred: deferred,
            missing: missing
        )
    }
}

public extension PmWorkTask {
    var requiresDetailResultVerification: Bool {
        status == .done && (completion == .humanApproval || completion == .humanChoice)
    }

    func resultBucket(
        verification: PmWorkTaskResultVerification = .present
    ) -> PmWorkTaskResultBucket {
        let normalizedReason = reason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if status == .failed {
            return .failed
        }
        if normalizedReason == "no_result"
            || normalizedReason == "provider_mcp_unsupported"
            || normalizedReason == "start_unknown" {
            return .missing
        }
        if status == .done {
            switch completion {
            case .checks:
                let hasRun = runId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                return hasRun ? .succeeded : .missing
            case .humanApproval, .humanChoice:
                switch verification {
                case .present: return .succeeded
                case .missing: return .missing
                case .pending, .failed: return .deferred
                }
            case .unknown, nil:
                return .deferred
            }
        }
        return .deferred
    }

    func resolveEvidence(
        verification: PmWorkTaskResultVerification = .present
    ) -> PmWorkTaskEvidenceSummary {
        let normalizedReason = reason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isChecks = completion == .checks
        let isChoice = completion == .humanChoice
        let isApproval = completion == .humanApproval
        let doneWithoutResult = verification == .missing && status == .done && !isChecks
        let doneResultUnverified = (verification == .pending || verification == .failed) && status == .done && !isChecks
        let bucket = resultBucket(verification: verification)

        let outcomeLabel: String = {
            if normalizedReason == "start_unknown" { return "관측 불가" }
            if normalizedReason == "provider_mcp_unsupported" { return "제출 불가" }
            if isChecks {
                if status == .done {
                    return (runId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false) ? "검사 완료" : "결과 없음"
                }
                if status == .failed { return "실패" }
                return statusLabelKo
            }
            if isChoice || isApproval {
                if doneWithoutResult { return "결과 없음" }
                if doneResultUnverified {
                    return verification == .failed ? "결과 확인 실패" : "결과 확인 대기"
                }
                if status == .done {
                    return isChoice ? "선택 완료" : "승인 완료"
                }
                if normalizedReason == "no_result" { return "결과 없음" }
                return statusLabelKo
            }
            return statusLabelKo
        }()

        let nextAction: String = {
            if doneWithoutResult { return "결과 없음 · 직접 확인 필요" }
            if doneResultUnverified {
                return verification == .failed ? "최신 결과를 다시 확인해 주세요." : "상세 결과를 확인하는 중이에요."
            }
            if bucket == .failed {
                return canResume ? "실패한 작업만 다시 시도" : "재시도 불가 · 사유 확인 필요"
            }
            if normalizedReason == "provider_mcp_unsupported" {
                return "결과 제출 불가 · 지원 실행기 필요"
            }
            if normalizedReason == "start_unknown" {
                return "시작 여부 미확인 · 중복 실행 주의"
            }
            if normalizedReason == "no_result" {
                return canResume ? "결과 없음 · 이어 하기로 재개" : "결과 없음 · 직접 확인 필요"
            }
            return statusLabelKo
        }()

        return PmWorkTaskEvidenceSummary(
            bucket: bucket,
            outcomeLabelKo: outcomeLabel,
            nextActionKo: nextAction
        )
    }
}

public extension PmWorkTaskDetail {
    func isResultMissing(for task: PmWorkTask) -> Bool {
        guard self.task.scopeKey == task.scopeKey else {
            return false
        }
        if task.completion == .checks {
            return task.runId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true
        }
        guard let result else {
            return true
        }
        if task.completion == .humanChoice && result.type == .result && result.choice == nil {
            return true
        }
        return false
    }
}

public struct PmWorkTasksView: Codable, Sendable, Equatable, Hashable {
    public let schema: String
    public let sessionId: String
    public let projectId: String
    public let revision: String
    public let pm: PmWorkTaskPmSummary?
    public let tasks: [PmWorkTask]

    public init(
        schema: String = PmWorkTasksContract.schema,
        sessionId: String,
        projectId: String,
        revision: String,
        pm: PmWorkTaskPmSummary? = nil,
        tasks: [PmWorkTask]
    ) {
        self.schema = schema
        self.sessionId = sessionId
        self.projectId = projectId
        self.revision = revision
        self.pm = pm
        self.tasks = tasks
    }

    private enum CodingKeys: String, CodingKey {
        case schema, sessionId, projectId, revision, pm, tasks
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let schema = try container.decode(String.self, forKey: .schema)
        guard schema == PmWorkTasksContract.schema else {
            throw DecodingError.dataCorruptedError(
                forKey: .schema,
                in: container,
                debugDescription: "Unsupported work tasks schema: \(schema)"
            )
        }
        self.schema = schema
        self.sessionId = try container.decode(String.self, forKey: .sessionId)
        self.projectId = try container.decode(String.self, forKey: .projectId)
        self.revision = try container.decode(String.self, forKey: .revision)
        self.pm = try container.decodeIfPresent(PmWorkTaskPmSummary.self, forKey: .pm)
        self.tasks = try container.decode([PmWorkTask].self, forKey: .tasks)
    }
}

public struct PmWorkTaskDetail: Codable, Sendable, Equatable, Hashable {
    public let task: PmWorkTask
    public let request: PmWorkTaskRequestDetail?
    public let result: PmWorkTaskResult?
    public let attempts: [PmWorkTaskAttempt]
    public let hasAttemptsField: Bool
    public let childItems: [PmWorkTaskChildItem]

    public init(
        task: PmWorkTask,
        request: PmWorkTaskRequestDetail? = nil,
        result: PmWorkTaskResult? = nil,
        attempts: [PmWorkTaskAttempt] = [],
        hasAttemptsField: Bool = true,
        childItems: [PmWorkTaskChildItem] = []
    ) {
        self.task = task
        self.request = request
        self.result = result
        self.attempts = attempts
        self.hasAttemptsField = hasAttemptsField
        self.childItems = childItems
    }

    private enum CodingKeys: String, CodingKey {
        case task, request, result, attempts, childItems
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.task = try container.decode(PmWorkTask.self, forKey: .task)
        self.request = try container.decodeIfPresent(PmWorkTaskRequestDetail.self, forKey: .request)
        self.result = try container.decodeIfPresent(PmWorkTaskResult.self, forKey: .result)
        let present = container.contains(.attempts)
        self.hasAttemptsField = present
        self.attempts = present
            ? (try container.decodeIfPresent([PmWorkTaskAttempt].self, forKey: .attempts) ?? [])
            : []
        self.childItems = try container.decodeIfPresent([PmWorkTaskChildItem].self, forKey: .childItems) ?? []
    }
}

public struct PmWorkTasksRealtimeEvent: Codable, Sendable, Equatable, Hashable {
    public let action: String
    public let projectId: String
    public let sessionId: String
    public let revision: String
    public let at: String

    public init(action: String, projectId: String, sessionId: String, revision: String, at: String) {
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

public enum PmWorkTasksStreamEvent: Sendable, Equatable {
    case updated(PmWorkTasksRealtimeEvent)
    case resync
    case disconnected
}

public protocol PmWorkTasksRepository: Sendable {
    func fetchWorkTasks(sessionId: String) async throws -> PmWorkTasksView
    func fetchWorkTaskDetail(sessionId: String, taskId: String) async throws -> PmWorkTaskDetail
    func pauseWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask
    func resumeWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask
    func continuePmTeam(sessionId: String) async throws -> ResumeRecoveryOutcome
}

public extension PmWorkTasksRepository {
    func continuePmTeam(sessionId: String) async throws -> ResumeRecoveryOutcome {
        throw DomainError.serverRefused(
            code: "capability_unavailable",
            message: "이 연결에서는 팀 이어 하기를 지원하지 않아요."
        )
    }
}
