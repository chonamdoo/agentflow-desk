import Foundation

public struct RunActionChoice: Codable, Sendable, Equatable, Hashable {
    public let label: String
    public let choiceKey: String

    public init(label: String, choiceKey: String) {
        self.label = label
        self.choiceKey = choiceKey
    }
}

public struct RunAction: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let index: Int
    public let op: String
    public let label: String
    public let actionKey: String?
    public let question: String?
    public let choices: [RunActionChoice]
    public let takesText: Bool

    public var id: Int { index }
    public var isDecision: Bool { op == "decide" }
    public var isSendable: Bool { actionKey != nil && (takesText || !isDecision || !choices.isEmpty) }

    public init(
        index: Int,
        op: String,
        label: String,
        actionKey: String?,
        question: String? = nil,
        choices: [RunActionChoice] = [],
        takesText: Bool = false
    ) {
        self.index = index
        self.op = op
        self.label = label
        self.actionKey = actionKey
        self.question = question
        self.choices = choices
        self.takesText = takesText
    }
}

public struct RunActionAnswer: Sendable, Equatable {
    public let choice: RunActionChoice?
    public let text: String?

    public init(choice: RunActionChoice? = nil, text: String? = nil) {
        self.choice = choice
        self.text = text
    }
}

public struct RunActionTarget: Codable, Sendable, Equatable, Hashable {
    public let project: String
    public let run: String
    public let action: RunAction

    public init(project: String, run: String, action: RunAction) {
        self.project = project
        self.run = run
        self.action = action
    }
}

public enum RunActionPhase: Sendable, Equatable {
    case sending
    case confirming(readsLeft: Int)
    case unconfirmed
    case finished
}

public struct RunActionAttempt: Sendable, Equatable {
    public static let confirmReads = 6
    public static let secondsBetweenReads = 2

    public let action: RunAction
    public let cardState: CardState
    public var phase: RunActionPhase
    public var result: ActionResult?
    public var error: String?
    public var outcomeUnknown: Bool

    public var isWaiting: Bool { phase != .finished }
    public var isOutcomeUnknown: Bool { outcomeUnknown && phase != .finished }

    public init(
        action: RunAction,
        cardState: CardState,
        phase: RunActionPhase = .sending,
        result: ActionResult? = nil,
        error: String? = nil,
        outcomeUnknown: Bool = false
    ) {
        self.action = action
        self.cardState = cardState
        self.phase = phase
        self.result = result
        self.error = error
        self.outcomeUnknown = outcomeUnknown
    }

    public func isReflected(in evidence: RunEvidence) -> Bool {
        evidence.cardState != cardState || !evidence.actions.contains { $0.actionKey == action.actionKey }
    }
}

public enum RunActionGate {
    public static func awaitsChange(after error: any Error) -> Bool {
        switch error as? DomainError {
        case .serverRefused(let code, _)?: return code == "action_unavailable"
        case .unauthorized?, .invalidInput?, .noActiveProfile?: return false
        default: return true
        }
    }

    public static func isOutcomeUnknown(after error: any Error) -> Bool {
        switch error as? DomainError {
        case .serverRefused?, .unauthorized?, .invalidInput?, .noActiveProfile?: return false
        default: return true
        }
    }

    public static func blockedReason(scope: MobileScope?) -> String? {
        switch scope {
        case .standard: return nil
        case nil: return "연결된 컴퓨터가 없어 지금은 실행할 수 없어요. 다시 연결해 주세요."
        default: return "이 기기는 보기만 할 수 있어요. 실행하려면 승인·검토 권한으로 다시 연결해 주세요."
        }
    }
}
