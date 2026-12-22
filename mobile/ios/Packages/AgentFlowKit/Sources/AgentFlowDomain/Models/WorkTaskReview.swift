import Foundation

public enum WorkDocumentFormat: String, Sendable, Equatable, Hashable {
    case markdown
    case html
    case svg
}

public struct WorkDocument: Sendable, Equatable, Hashable {
    public let format: WorkDocumentFormat
    public let content: String

    public init(format: WorkDocumentFormat, content: String) {
        self.format = format
        self.content = content
    }
}

public struct WorkChoice: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String
    public let document: WorkDocument

    public init(id: String, title: String, document: WorkDocument) {
        self.id = id
        self.title = title
        self.document = document
    }
}

public struct WorkSend: Sendable, Equatable, Hashable {
    public let account: String
    public let recipients: [String]
    public let subject: String?
    public let body: String
    public let threadId: String?

    public init(account: String, recipients: [String], subject: String?, body: String, threadId: String?) {
        self.account = account
        self.recipients = recipients
        self.subject = subject
        self.body = body
        self.threadId = threadId
    }
}

public enum WorkTaskReview: Sendable, Equatable, Hashable {
    case choice(summary: String?, choices: [WorkChoice])
    case approval(summary: String?, document: WorkDocument)
    case send(WorkSend)
}

public struct WorkTaskOutcome: Sendable, Equatable, Hashable {
    public let title: String
    public let review: WorkTaskReview?
    public let chosenId: String?

    public init(title: String, review: WorkTaskReview?, chosenId: String?) {
        self.title = title
        self.review = review
        self.chosenId = chosenId
    }
}

public struct WorkTaskDetail: Sendable, Equatable, Hashable {
    public let taskId: String
    public let requestId: String?
    public let review: WorkTaskReview?
    public let context: String?
    public let outcome: WorkTaskOutcome?

    public init(taskId: String, requestId: String?, review: WorkTaskReview?, context: String?, outcome: WorkTaskOutcome?) {
        self.taskId = taskId
        self.requestId = requestId
        self.review = review
        self.context = context
        self.outcome = outcome
    }
}

public enum WorkTaskAnswer: Sendable, Equatable, Hashable {
    case choose(String)
    case revise(String)
    case approve
    case deny(String?)
}

public struct WorkPlanItem: Identifiable, Sendable, Equatable, Hashable {
    public let ref: String
    public let title: String
    public let goal: String
    public let completion: String
    public let after: [String]
    public let check: String?
    public let files: [String]

    public var id: String { ref }

    public init(ref: String, title: String, goal: String, completion: String, after: [String], check: String?, files: [String]) {
        self.ref = ref
        self.title = title
        self.goal = goal
        self.completion = completion
        self.after = after
        self.check = check
        self.files = files
    }

    public var note: String {
        let finish: String? = switch completion {
        case "checks": "검사를 모두 통과하면 완료"
        case "human_choice": "결과 하나를 고르면 완료"
        case "human_approval": "결과를 승인하면 완료"
        default: nil
        }
        let start = after.isEmpty ? nil : "\(after.joined(separator: ", ")) 뒤에 시작"
        return [finish, start].compactMap { $0 }.joined(separator: " · ")
    }
}

public struct WorkPlan: Identifiable, Sendable, Equatable, Hashable {
    public let batchId: String
    public let items: [WorkPlanItem]

    public var id: String { batchId }

    public init(batchId: String, items: [WorkPlanItem]) {
        self.batchId = batchId
        self.items = items
    }
}
