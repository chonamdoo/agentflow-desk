import Foundation

public struct AttachStop: Sendable, Equatable, Identifiable {
    public let projectId: String
    public let cardKey: String
    public let runId: String?
    public let title: String
    public let code: String
    public let count: Int?
    public let until: Date?

    public init(
        projectId: String,
        cardKey: String,
        runId: String?,
        title: String,
        code: String,
        count: Int? = nil,
        until: Date? = nil
    ) {
        self.projectId = projectId
        self.cardKey = cardKey
        self.runId = runId
        self.title = title
        self.code = code
        self.count = count
        self.until = until
    }

    public var id: String { "\(projectId)/\(cardKey)/\(runId ?? "")" }

    public func reasonText(timeZone: TimeZone = .current) -> String {
        switch code {
        case "no_scope":
            return "격리 설정 없이 시작한 작업이라 AI가 이어서 하지 못해요."
        case "unsupported":
            return "이 프로바이더는 작업을 자동으로 이어서 하지 못해요."
        case "needs_interactive_session":
            return "지금 권한으로는 AI가 혼자 이어서 하지 못해요."
        case "provider_not_locked":
            return "이 프로바이더의 실행 파일을 확인하지 못해 시작하지 못했어요."
        case "backed_off":
            var parts = ["시작하자마자 꺼지는 일이 되풀이돼 잠시 쉬고 있어요"]
            if let count { parts.append("\(count)회") }
            if let until { parts.append("\(BoardCard.clock(until, timeZone: timeZone))에 다시 시도") }
            return parts.joined(separator: " · ")
        case "stalled":
            let stalled = "진행이 없어서 멈췄어요"
            guard let count else { return stalled }
            return "\(stalled) · \(count)턴"
        default:
            return "붙이지 못함"
        }
    }

    public var nextStepText: String {
        switch code {
        case "no_scope":
            return "컴퓨터에서 af scope init을 실행한 뒤 작업을 새로 시작해 주세요."
        case "unsupported":
            return "컴퓨터에서 직접 이어서 하거나 다른 프로바이더로 새로 시작해 주세요."
        case "needs_interactive_session":
            return "컴퓨터에서 직접 이어서 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요. 바꾼 권한은 새로 시작한 작업부터 적용돼요."
        case "provider_not_locked":
            return "컴퓨터에서 프로바이더가 설치돼 있는지 확인해 주세요."
        case "backed_off":
            return "기다리면 자동으로 다시 시도해요. 계속되면 컴퓨터에서 이 작업을 확인해 주세요."
        case "stalled":
            return "컴퓨터에서 작업을 확인한 뒤 다시 붙이기를 눌러 주세요."
        default:
            return "컴퓨터에서 이 작업의 상태를 확인해 주세요."
        }
    }
}
