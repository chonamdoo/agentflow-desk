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

public struct PmWorkTaskPmSummary: Codable, Sendable, Equatable, Hashable {
    public let answerCount: Int
    public let latestAnswerAt: String?

    public init(answerCount: Int, latestAnswerAt: String? = nil) {
        self.answerCount = answerCount
        self.latestAnswerAt = latestAnswerAt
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

public struct PmWorkTaskAttempt: Codable, Sendable, Equatable, Hashable {
    public let attempt: Int
    public let sessionId: String?
    public let status: PmWorkTaskStatus
    public let reason: String?
    public let startedAt: String?
    public let endedAt: String?

    public init(
        attempt: Int,
        sessionId: String? = nil,
        status: PmWorkTaskStatus,
        reason: String? = nil,
        startedAt: String? = nil,
        endedAt: String? = nil
    ) {
        self.attempt = attempt
        self.sessionId = sessionId
        self.status = status
        self.reason = reason
        self.startedAt = startedAt
        self.endedAt = endedAt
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
        request: PmWorkTaskRequestRef? = nil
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
    }

    private enum CodingKeys: String, CodingKey {
        case id, ref, batchId, kind, title, status, reason, activity, completion, waitingFor, todo
        case provider, model, effort, attempt, sessionId, runId, changedFiles
        case startedAt, endedAt, elapsedMs, canPause, canResume, parentArchived, request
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

    public init(
        task: PmWorkTask,
        request: PmWorkTaskRequestDetail? = nil,
        result: PmWorkTaskResult? = nil,
        attempts: [PmWorkTaskAttempt] = [],
        hasAttemptsField: Bool = true
    ) {
        self.task = task
        self.request = request
        self.result = result
        self.attempts = attempts
        self.hasAttemptsField = hasAttemptsField
    }

    private enum CodingKeys: String, CodingKey {
        case task, request, result, attempts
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
}
