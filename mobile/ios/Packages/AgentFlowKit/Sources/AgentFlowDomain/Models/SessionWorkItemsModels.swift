import Foundation

public enum SessionWorkItemStatus: String, CaseIterable, Sendable, Equatable, Hashable, Codable {
    case open = "open"
    case inProgress = "in_progress"
    case blocked = "blocked"
    case verifiedDone = "verified_done"
    case droppedByUser = "dropped_by_user"

    public var labelKo: String {
        switch self {
        case .open:
            return "열림"
        case .inProgress:
            return "진행 중"
        case .blocked:
            return "막힘"
        case .verifiedDone:
            return "검증 완료"
        case .droppedByUser:
            return "사용자 제외"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .open:
            return .idle
        case .inProgress:
            return .running
        case .blocked:
            return .needs
        case .verifiedDone:
            return .done
        case .droppedByUser:
            return .refusal
        }
    }

    public var isTerminal: Bool {
        self == .verifiedDone || self == .droppedByUser
    }
}

public struct SessionWorkItem: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let sessionId: String
    public let projectId: String?
    public let originTurnSeq: Int
    public let title: String
    public let assignee: String?
    public let dependsOn: [String]
    public let verbatimConstraint: String?
    public let status: SessionWorkItemStatus
    public let evidenceRef: String?
    public let revision: Int
    public let pinned: Bool
    public let humanProtected: Bool
    public let lastEditor: WorkItemEditor?
    public let createdAt: String
    public let updatedAt: String

    public init(
        id: String,
        sessionId: String,
        projectId: String?,
        originTurnSeq: Int,
        title: String,
        assignee: String?,
        dependsOn: [String],
        verbatimConstraint: String?,
        status: SessionWorkItemStatus,
        evidenceRef: String?,
        revision: Int,
        pinned: Bool = false,
        humanProtected: Bool = false,
        lastEditor: WorkItemEditor? = nil,
        createdAt: String,
        updatedAt: String
    ) {
        self.id = id
        self.sessionId = sessionId
        self.projectId = projectId
        self.originTurnSeq = originTurnSeq
        self.title = title
        self.assignee = assignee
        self.dependsOn = dependsOn
        self.verbatimConstraint = verbatimConstraint
        self.status = status
        self.evidenceRef = evidenceRef
        self.revision = revision
        self.pinned = pinned
        self.humanProtected = humanProtected
        self.lastEditor = lastEditor
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }
}

public struct SessionWorkItemHistoryEntry: Identifiable, Sendable, Equatable, Hashable {
    public let id: Int
    public let sessionId: String
    public let workItemId: String
    public let revision: Int
    public let action: String
    public let actor: String
    public let fromStatus: SessionWorkItemStatus?
    public let toStatus: SessionWorkItemStatus
    public let title: String
    public let assignee: String?
    public let dependsOn: [String]
    public let verbatimConstraint: String?
    public let evidenceRef: String?
    public let idempotencyKey: String?
    public let createdAt: String

    public init(
        id: Int,
        sessionId: String,
        workItemId: String,
        revision: Int,
        action: String,
        actor: String,
        fromStatus: SessionWorkItemStatus?,
        toStatus: SessionWorkItemStatus,
        title: String,
        assignee: String?,
        dependsOn: [String],
        verbatimConstraint: String?,
        evidenceRef: String?,
        idempotencyKey: String?,
        createdAt: String
    ) {
        self.id = id
        self.sessionId = sessionId
        self.workItemId = workItemId
        self.revision = revision
        self.action = action
        self.actor = actor
        self.fromStatus = fromStatus
        self.toStatus = toStatus
        self.title = title
        self.assignee = assignee
        self.dependsOn = dependsOn
        self.verbatimConstraint = verbatimConstraint
        self.evidenceRef = evidenceRef
        self.idempotencyKey = idempotencyKey
        self.createdAt = createdAt
    }
}

public struct SessionWorkItemsSnapshot: Sendable, Equatable {
    public let sessionId: String
    public let workItems: [SessionWorkItem]
    public let completionAuthority: String
    public let isRunDoneTruth: Bool

    public init(
        sessionId: String,
        workItems: [SessionWorkItem],
        completionAuthority: String,
        isRunDoneTruth: Bool
    ) {
        self.sessionId = sessionId
        self.workItems = workItems
        self.completionAuthority = completionAuthority
        self.isRunDoneTruth = false
        _ = isRunDoneTruth
    }
}

public struct SessionWorkItemMutationResult: Sendable, Equatable {
    public let sessionId: String
    public let workItem: SessionWorkItem
    public let workItems: [SessionWorkItem]
    public let seq: Int
    public let deduplicated: Bool
    public let completionAuthority: String
    public let isRunDoneTruth: Bool

    public init(
        sessionId: String,
        workItem: SessionWorkItem,
        workItems: [SessionWorkItem],
        seq: Int,
        deduplicated: Bool,
        completionAuthority: String,
        isRunDoneTruth: Bool
    ) {
        self.sessionId = sessionId
        self.workItem = workItem
        self.workItems = workItems
        self.seq = seq
        self.deduplicated = deduplicated
        self.completionAuthority = completionAuthority
        self.isRunDoneTruth = false
        _ = isRunDoneTruth
    }
}

public struct SessionWorkItemsHistorySnapshot: Sendable, Equatable {
    public let sessionId: String
    public let workItemId: String?
    public let workItem: SessionWorkItem?
    public let history: [SessionWorkItemHistoryEntry]
    public let completionAuthority: String
    public let isRunDoneTruth: Bool

    public init(
        sessionId: String,
        workItemId: String?,
        workItem: SessionWorkItem?,
        history: [SessionWorkItemHistoryEntry],
        completionAuthority: String,
        isRunDoneTruth: Bool
    ) {
        self.sessionId = sessionId
        self.workItemId = workItemId
        self.workItem = workItem
        self.history = history
        self.completionAuthority = completionAuthority
        self.isRunDoneTruth = false
        _ = isRunDoneTruth
    }
}

public struct SessionWorkItemCreateInput: Sendable, Equatable {
    public let title: String
    public let assignee: String?
    public let dependsOn: [String]
    public let verbatimConstraint: String?
    public let status: SessionWorkItemStatus
    public let expectedRevision: Int?
    public let idempotencyKey: String

    public init(
        title: String,
        assignee: String? = nil,
        dependsOn: [String] = [],
        verbatimConstraint: String? = nil,
        status: SessionWorkItemStatus = .open,
        expectedRevision: Int? = nil,
        idempotencyKey: String = UUID().uuidString
    ) {
        self.title = title
        self.assignee = assignee
        self.dependsOn = dependsOn
        self.verbatimConstraint = verbatimConstraint
        self.status = status
        self.expectedRevision = expectedRevision
        self.idempotencyKey = idempotencyKey
    }
}

public struct SessionWorkItemTransitionInput: Sendable, Equatable {
    public let status: SessionWorkItemStatus?
    public let evidenceRef: String?
    public let title: String?
    public let assignee: String?
    public let dependsOn: [String]?
    public let verbatimConstraint: String?
    public let expectedRevision: Int
    public let idempotencyKey: String

    public init(
        status: SessionWorkItemStatus? = nil,
        evidenceRef: String? = nil,
        title: String? = nil,
        assignee: String? = nil,
        dependsOn: [String]? = nil,
        verbatimConstraint: String? = nil,
        expectedRevision: Int,
        idempotencyKey: String = UUID().uuidString
    ) {
        self.status = status
        self.evidenceRef = evidenceRef
        self.title = title
        self.assignee = assignee
        self.dependsOn = dependsOn
        self.verbatimConstraint = verbatimConstraint
        self.expectedRevision = expectedRevision
        self.idempotencyKey = idempotencyKey
    }
}

public enum SessionWorkItemsPolicy {
    public static let runDoneBoundaryNoticeKo = "세션 체크리스트는 에이전트가 보고한 할 일이나 봇 결과와 별개이며, 완료로 표시해도 서버의 완료 판정은 바뀌지 않습니다."

    public static func canMutate(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        isConnected: Bool
    ) -> Bool {
        isConnected
            && scope == .standard
            && !estopActive
            && hostMode != .quarantine
            && hostMode != .adopting
    }

    public static func validateTransition(
        targetStatus: SessionWorkItemStatus?,
        evidenceRef: String?
    ) -> String? {
        if targetStatus == .verifiedDone {
            let trimmed = evidenceRef?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if trimmed.isEmpty {
                return "검증 완료로 닫으려면 종결 증거(evidenceRef)를 입력해야 합니다."
            }
        }
        return nil
    }

    public static func conflictCode(from error: Error) -> WorkItemConflictCode? {
        guard let domainError = error as? DomainError else { return nil }
        switch domainError {
        case .serverRefused(let code, _):
            let lowered = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return WorkItemConflictCode(rawValue: lowered)
        default:
            return nil
        }
    }

    public static func isStaleRevisionConflict(_ error: Error) -> Bool {
        if conflictCode(from: error) == .revisionConflict {
            return true
        }
        guard let domainError = error as? DomainError else { return false }
        switch domainError {
        case .serverRefused(let code, _):
            let lowered = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return lowered.contains("revision") || lowered.contains("conflict") || lowered == "http_409"
        case .networkFailure(let message):
            return message.contains("HTTP 409")
        default:
            return false
        }
    }

    public static func userFacingError(_ error: Error) -> String {
        if let code = conflictCode(from: error) {
            return code.messageKo
        }
        if isStaleRevisionConflict(error) {
            return WorkItemConflictCode.revisionConflict.messageKo
        }
        if let domainError = error as? DomainError {
            switch domainError {
            case .unauthorized:
                return "기기 권한이 철회되었거나 만료되었습니다. 다시 연결한 뒤 확인하세요."
            case .actionForbiddenOnMobile:
                return "읽기 전용 연결에서는 작업 항목을 수정할 수 없습니다."
            case .serverRefused(let code, let message):
                let lowered = code.lowercased()
                if lowered == "mobile_readonly" || lowered == "readonly_scope" || lowered == "forbidden" {
                    return "읽기 전용 연결 또는 권한 부족으로 작업 항목을 변경할 수 없습니다."
                }
                return UserFacingCopy.refusalMessageKo(code: code, fallback: message.isEmpty ? "서버가 작업 항목 변경을 거절했습니다." : message)
            default:
                return domainError.userFacingMessageKo
            }
        }
        return UserFacingCopy.errorMessageKo(error)
    }
}

public protocol SessionWorkItemsRepository: Sendable {
    func fetchWorkItems(sessionId: String) async throws -> SessionWorkItemsSnapshot
    func createWorkItem(sessionId: String, input: SessionWorkItemCreateInput) async throws -> SessionWorkItemMutationResult
    func transitionWorkItem(
        sessionId: String,
        workItemId: String,
        input: SessionWorkItemTransitionInput
    ) async throws -> SessionWorkItemMutationResult
    func fetchHistory(sessionId: String, workItemId: String?) async throws -> SessionWorkItemsHistorySnapshot
}
