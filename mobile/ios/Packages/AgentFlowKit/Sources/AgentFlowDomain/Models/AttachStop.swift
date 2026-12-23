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
            return "실행 범위가 없어 워커를 붙일 수 없습니다. 실행 범위를 초기화한 뒤 새로 시작해 주세요."
        case "unsupported":
            return "자동 연결을 지원하지 않는 프로바이더입니다."
        case "needs_interactive_session":
            return "비대화형 권한 방식이 없어 대화형 세션이 필요합니다."
        case "provider_not_locked":
            return "프로바이더 잠금 목록에 없어 워커를 붙일 수 없습니다."
        case "backed_off":
            var parts = ["빠른 종료가 반복되어 잠시 쉬는 중입니다"]
            if let count { parts.append("\(count)회") }
            if let until { parts.append("재시도 예정: \(BoardCard.clock(until, timeZone: timeZone))") }
            return parts.joined(separator: " · ")
        case "stalled":
            let stalled = "진전 없는 턴이 이어져 연결이 멈췄습니다"
            guard let count else { return stalled }
            return "\(stalled) · \(count)턴"
        default:
            return "붙이지 못함"
        }
    }

    public var nextStepText: String {
        switch code {
        case "no_scope":
            return "컴퓨터에서 이 작업의 실행 범위를 초기화한 뒤 새로 시작해 주세요."
        case "unsupported":
            return "컴퓨터에서 이 작업을 직접 이어 하거나, 다른 프로바이더로 새로 시작해 주세요."
        case "needs_interactive_session":
            return "컴퓨터에서 이 작업을 직접 이어 하거나, 프로젝트 권한과 권한 상한 설정을 확인해 주세요."
        case "provider_not_locked":
            return "컴퓨터에서 이 프로바이더의 설치 상태와 잠금 목록을 확인해 주세요."
        case "backed_off":
            return "기다리면 자동으로 다시 시도합니다. 계속되면 컴퓨터에서 이 작업을 확인해 주세요."
        case "stalled":
            return "컴퓨터에서 이 작업을 확인한 뒤 '다시 붙이기'를 눌러 주세요."
        default:
            return "컴퓨터에서 이 작업의 상태를 확인해 주세요."
        }
    }
}
