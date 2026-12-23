import Foundation

public enum WorkTaskStatus: String, CaseIterable, Sendable, Equatable, Hashable {
    case notStarted = "not_started"
    case waiting
    case running
    case needsReview = "needs_review"
    case paused
    case failed
    case done

    public init(wire: String?) {
        self = Self(rawValue: wire?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "") ?? .needsReview
    }

    public var label: String {
        switch self {
        case .notStarted: "시작 전"
        case .waiting: "대기"
        case .running: "진행 중"
        case .needsReview: "확인 필요"
        case .paused: "멈춤"
        case .failed: "실패"
        case .done: "완료"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .notStarted, .waiting: .idle
        case .running: .running
        case .needsReview: .needs
        case .paused: .human
        case .failed: .failed
        case .done: .done
        }
    }

    fileprivate var labelsItsNote: Bool {
        switch self {
        case .needsReview, .paused, .failed: true
        case .notStarted, .waiting, .running, .done: false
        }
    }
}

public struct WorkTaskRequest: Identifiable, Sendable, Equatable, Hashable {
    public static func isRequestId(_ id: String) -> Bool { id.hasPrefix("wreq-") }

    public enum Kind: String, Sendable, Equatable, Hashable {
        case result
        case question
        case send
        case sendCheck = "send_check"
        case unknown = ""

        public init(wire: String?) {
            self = Self(rawValue: wire?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "") ?? .unknown
        }
    }

    public let id: String
    public let kind: Kind
    public let title: String
    public let options: [SessionQuestionOption]

    public init(id: String, kind: Kind, title: String, options: [SessionQuestionOption] = []) {
        self.id = id
        self.kind = kind
        self.title = title
        self.options = options
    }

    public var question: SessionUserQuestion? {
        let question: SessionQuestion
        switch kind {
        case .question:
            question = SessionQuestion(id: "answer", prompt: title, options: options, allowsFreeText: true)
        case .sendCheck:
            question = SessionQuestion(id: "choice", prompt: title, options: options.isEmpty ? Self.sendCheckOptions : options)
        case .result, .send, .unknown:
            return nil
        }
        return SessionUserQuestion(id: id, requestId: id, status: .pending, questions: [question])
    }

    private static let sendCheckOptions = [
        SessionQuestionOption(id: "sent", label: "보냈어요"),
        SessionQuestionOption(id: "not_sent", label: "보내지 않았어요")
    ]
}

public struct WorkTask: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String
    public let status: WorkTaskStatus
    public let reason: String?
    public let activity: String?
    public let waitingFor: [String]
    public let todoDone: Int?
    public let todoTotal: Int?
    public let sessionId: String?
    public let startedAt: Date?
    public let endedAt: Date?
    public let canResume: Bool
    public let request: WorkTaskRequest?
    public let batchId: String?

    public init(
        id: String,
        title: String,
        status: WorkTaskStatus,
        reason: String? = nil,
        activity: String? = nil,
        waitingFor: [String] = [],
        todoDone: Int? = nil,
        todoTotal: Int? = nil,
        sessionId: String? = nil,
        startedAt: Date? = nil,
        endedAt: Date? = nil,
        canResume: Bool = false,
        request: WorkTaskRequest? = nil,
        batchId: String? = nil
    ) {
        self.id = id
        self.title = title
        self.status = status
        self.reason = reason
        self.activity = activity
        self.waitingFor = waitingFor
        self.todoDone = todoDone
        self.todoTotal = todoTotal
        self.sessionId = sessionId
        self.startedAt = startedAt
        self.endedAt = endedAt
        self.canResume = canResume
        self.request = request
        self.batchId = batchId
    }

    public var startIsUnknown: Bool { reason == "start_unknown" }

    public var isUnfinished: Bool {
        status != .done && status != .notStarted && !["withdrawn", "cancelled", "run_failed"].contains(reason ?? "")
    }

    public var awaitsPlanApproval: Bool { status == .notStarted && reason == "plan_not_approved" }

    public var progressLabel: String? {
        guard status == .running, let todoDone, let todoTotal, todoTotal > 0 else { return nil }
        return "\(todoDone)/\(todoTotal)"
    }

    public var detail: String? { activity ?? reasonNote }

    public var note: String {
        guard status.labelsItsNote else { return detail ?? status.label }
        return [status.label, detail].compactMap { $0 }.joined(separator: " · ")
    }

    public func elapsedLabel(now: Date) -> String? {
        guard let startedAt else { return nil }
        let minutes = Int(max(0, (endedAt ?? now).timeIntervalSince(startedAt)) / 60)
        switch minutes {
        case ..<1: return "1분 미만"
        case ..<60: return "\(minutes)분"
        case ..<(60 * 24): return "\(minutes / 60)시간"
        default: return "\(minutes / (60 * 24))일"
        }
    }

    private var reasonNote: String? {
        switch reason {
        case "plan_not_approved": "계획을 승인하면 시작해요"
        case "dependency": waitingFor.isEmpty ? "앞 작업이 끝나면 시작" : "\(waitingFor.joined(separator: ", ")) 작업이 끝나면 시작"
        case "slot": "자리가 나면 시작"
        case "host_hold": "호스트 점검이 끝나면 시작"
        case "result": "결과가 나왔어요"
        case "question": "질문이 있어요"
        case "send": "보내기 전에 확인이 필요해요"
        case "send_check": "보냈는지 확인해 주세요"
        case "no_result": "결과 없이 끝났어요"
        case "start_unknown": "시작했는지 알 수 없어요"
        case "run_needs_you": "실행 중에 확인이 필요해요"
        case "estop": "전체 정지로 멈췄어요"
        case "server_restarted": "서버를 다시 켜서 멈췄어요"
        case "turn_interrupted": "답변을 멈췄어요"
        case "turn_failed": "답변하다 실패했어요"
        case "start_failed": "시작하지 못했어요"
        case "run_failed": "실행하다 실패했어요"
        case "withdrawn": "취소됐어요"
        default: nil
        }
    }
}

public enum OpenTasksChoice: Sendable {
    case keep
    case stop
}

public enum SessionArchiveAttempt: Sendable, Equatable {
    case archived(SessionArchiveOutcome)
    case notStopped(openCount: Int)
}

public struct WorkTaskBoard: Sendable, Equatable, Hashable {
    public let sessionId: String
    public let revision: String
    public let pmAnswerCount: Int
    public let tasks: [WorkTask]
    public let projectId: String

    public init(sessionId: String, revision: String, pmAnswerCount: Int, tasks: [WorkTask], projectId: String = "") {
        self.sessionId = sessionId
        self.revision = revision
        self.pmAnswerCount = pmAnswerCount
        self.tasks = tasks
        self.projectId = projectId
    }

    public var active: [WorkTask] {
        tasks.filter { [.running, .needsReview, .paused, .failed].contains($0.status) }
    }

    public var planned: [WorkTask] {
        tasks.filter(\.awaitsPlanApproval)
    }

    public var waiting: [WorkTask] {
        tasks.filter { [.waiting, .notStarted].contains($0.status) && !$0.awaitsPlanApproval }
    }

    public var done: [WorkTask] {
        tasks.filter { $0.status == .done }
    }

    public var isShown: Bool {
        !planned.isEmpty || tasks.contains { $0.status != .notStarted }
    }

    private func count(_ status: WorkTaskStatus) -> Int {
        tasks.filter { $0.status == status }.count
    }

    public var stripStatus: WorkTaskStatus {
        [WorkTaskStatus.needsReview, .running, .paused].first { count($0) > 0 }
            ?? (!planned.isEmpty ? .notStarted : tasks.allSatisfy { $0.status == .done } ? .done : .waiting)
    }

    public var stripLabel: String {
        switch stripStatus {
        case .needsReview: "확인 필요 \(count(.needsReview)) · 작업 \(tasks.count)개"
        case .running: "작업 \(count(.running))개 진행 중"
        case .paused: "멈춘 작업 \(count(.paused))개"
        case .notStarted: "승인할 계획 · 작업 \(planned.count)개"
        case .waiting, .failed, .done: "작업 \(tasks.count)개"
        }
    }

    public var summary: String {
        let counts = [WorkTaskStatus.running, .needsReview, .paused, .failed].compactMap { status in
            count(status) > 0 ? "\(count(status))개 \(status.label)" : nil
        }
        if !counts.isEmpty { return counts.joined(separator: " · ") }
        if !planned.isEmpty { return "승인을 기다리는 중" }
        return waiting.isEmpty ? "모두 끝남" : "시작을 기다리는 중"
    }
}

public protocol WorkTasksRepository: Sendable {
    func workTasks(sessionId: String) async throws -> WorkTaskBoard?
    func resumeWorkTask(sessionId: String, taskId: String) async throws
    func workTaskDetail(sessionId: String, taskId: String) async throws -> WorkTaskDetail
    func answerWorkTask(taskSessionId: String, requestId: String, answer: WorkTaskAnswer) async throws
    func proposedWorkPlans(projectId: String) async throws -> [WorkPlan]
}
