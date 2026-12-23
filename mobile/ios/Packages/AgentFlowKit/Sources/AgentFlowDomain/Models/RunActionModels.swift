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

public enum RunActionGate {
    public static func blockedReason(scope: MobileScope?) -> String? {
        switch scope {
        case .standard: return nil
        case nil: return "연결된 컴퓨터가 없어 지금은 실행할 수 없어요. 다시 연결해 주세요."
        default: return "이 기기는 보기만 할 수 있어요. 실행하려면 승인·검토 권한으로 다시 연결해 주세요."
        }
    }
}
