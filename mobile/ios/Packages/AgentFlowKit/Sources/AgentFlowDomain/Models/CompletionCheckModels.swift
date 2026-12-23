import Foundation

public struct CompletionCheckFailure: Codable, Sendable, Equatable, Hashable {
    public let command: String
    public let exitCode: Int?
    public let timedOut: Bool

    public init(command: String, exitCode: Int? = nil, timedOut: Bool = false) {
        self.command = command
        self.exitCode = exitCode
        self.timedOut = timedOut
    }
}

public struct CompletionCheck: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let state: String?
    public let status: String?
    public let reason: String?
    public let stoppedBy: String?
    public let stopDetail: String?
    public let returnedCount: Int?
    public let maxReturns: Int?
    public let failures: [CompletionCheckFailure]
    public let autoTurnIds: [String]
    public let afterMessageId: String?

    public init(
        id: String,
        state: String? = nil,
        status: String? = nil,
        reason: String? = nil,
        stoppedBy: String? = nil,
        stopDetail: String? = nil,
        returnedCount: Int? = nil,
        maxReturns: Int? = nil,
        failures: [CompletionCheckFailure] = [],
        autoTurnIds: [String] = [],
        afterMessageId: String? = nil
    ) {
        self.id = id
        self.state = state
        self.status = status
        self.reason = reason
        self.stoppedBy = stoppedBy
        self.stopDetail = stopDetail
        self.returnedCount = returnedCount
        self.maxReturns = maxReturns
        self.failures = failures
        self.autoTurnIds = autoTurnIds
        self.afterMessageId = afterMessageId
    }
}

public struct CompletionCheckPlacement: Sendable, Equatable {
    public let leading: [CompletionCheck]
    public let trailing: [CompletionCheck]
    private let byMessage: [String: [CompletionCheck]]

    public init(checks: [CompletionCheck], messageIds: [String], isOpen: Bool) {
        let known = Set(messageIds)
        var leading: [CompletionCheck] = []
        var trailing: [CompletionCheck] = []
        var byMessage: [String: [CompletionCheck]] = [:]
        let shown = isOpen ? checks : []
        for check in shown {
            guard let anchor = check.afterMessageId else {
                leading.append(check)
                continue
            }
            if known.contains(anchor) {
                byMessage[anchor, default: []].append(check)
            } else {
                trailing.append(check)
            }
        }
        self.leading = leading
        self.trailing = trailing
        self.byMessage = byMessage
    }

    public func after(_ messageId: String) -> [CompletionCheck] {
        byMessage[messageId] ?? []
    }
}

public struct CompletionCheckPresentation: Sendable, Equatable {
    public let title: String
    public let lines: [String]
    public let tone: StatusTone

    private static let notRunTitle = "실행하지 못함"

    private init(title: String, lines: [String] = [], tone: StatusTone = .idle) {
        self.title = title
        self.lines = lines
        self.tone = tone
    }

    public init(_ check: CompletionCheck) {
        guard !Self.hasUnknownReason(check) else {
            self = Self(title: Self.notRunTitle)
            return
        }
        switch check.state {
        case "check_pending":
            self = Self.running(
                check,
                check.stopDetail == "check_group_unverified" ? "앞선 검사가 아직 끝나지 않아 기다리는 중" : "검사를 기다리는 중"
            )
        case "check_running":
            self = Self.running(check, "검사하는 중")
        case "retry_queued":
            self = Self.running(check, "실패를 돌려보내는 중" + Self.progress(check))
        case "retry_running":
            self = Self.running(check, "고치는 중" + Self.progress(check))
        case "reported":
            self = Self.reported(check)
        default:
            self = Self(title: Self.notRunTitle)
        }
    }

    private static func running(_ check: CompletionCheck, _ title: String) -> Self {
        Self(title: title, lines: check.failures.map { "지난번 실패한 명령: \(failureText($0))" }, tone: .running)
    }

    private static func reported(_ check: CompletionCheck) -> Self {
        let returned = check.returnedCount ?? 0
        switch check.status {
        case "passed":
            return Self(title: "검사 통과", lines: returned >= 1 ? ["\(returned)번 고친 뒤 통과"] : [], tone: .done)
        case "failed":
            return Self(
                title: "검사 실패",
                lines: [reasonText(check), autoTurnText(check)].compactMap { $0 }
                    + check.failures.map { "실패한 명령: \(failureText($0))" },
                tone: check.stopDetail == "unattended_write_unavailable" ? .idle : .failed
            )
        case "not_run":
            return Self(title: notRunTitle, lines: [reasonText(check), autoTurnText(check)].compactMap { $0 })
        default:
            return Self(title: notRunTitle)
        }
    }

    private static func progress(_ check: CompletionCheck) -> String {
        guard let returned = check.returnedCount, let max = check.maxReturns else { return "" }
        return " (\(returned)/\(max))"
    }

    private static func autoTurnText(_ check: CompletionCheck) -> String? {
        guard let returned = check.returnedCount, returned >= 1, check.reason != "limit_reached" else { return nil }
        return "자동 턴 \(returned)번"
    }

    private static func failureText(_ failure: CompletionCheckFailure) -> String {
        if failure.timedOut { return "\(failure.command) (시간 초과)" }
        guard let exitCode = failure.exitCode else { return failure.command }
        return "\(failure.command) (종료 코드 \(exitCode))"
    }

    private static let reasonTexts: [String: String] = [
        "limit_reached": "3번 고쳤지만 통과하지 못했어요",
        "no_progress": "바뀐 것이 없어 멈췄어요",
        "retry_unavailable": "자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요",
        "interrupted": "중간에 끊겼어요",
        "approval_required": "검사 명령을 다시 승인해야 해요",
        "remote_host": "원격 프로젝트에서는 아직 검사하지 않아요",
        "check_error": "검사를 시작하지 못했어요"
    ]

    private static let stoppedTexts: [String: String] = [
        "user_message": "새 메시지를 보내서 멈췄어요",
        "cancel": "취소해서 멈췄어요",
        "estop": "비상 정지로 멈췄어요",
        "project_paused": "프로젝트를 멈춰서 검사도 멈췄어요",
        "provider_disabled": "프로바이더를 꺼서 멈췄어요",
        "usage_limit": "사용량 한도에 닿아 멈췄어요",
        "policy_denied": "권한 규칙 때문에 멈췄어요",
        "approval_changed": "검사 명령이나 승인이 바뀌어 멈췄어요",
        "feature_disabled": "기능이 꺼져서 멈췄어요"
    ]

    private static func hasUnknownReason(_ check: CompletionCheck) -> Bool {
        if let reason = check.reason, reason != "stopped", reasonTexts[reason] == nil { return true }
        if let stoppedBy = check.stoppedBy, stoppedTexts[stoppedBy] == nil { return true }
        return false
    }

    private static func reasonText(_ check: CompletionCheck) -> String? {
        guard let reason = check.reason else { return nil }
        return reason == "stopped" ? check.stoppedBy.flatMap { stoppedTexts[$0] } : reasonTexts[reason]
    }
}
