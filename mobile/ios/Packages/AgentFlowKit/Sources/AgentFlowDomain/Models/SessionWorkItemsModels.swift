import CryptoKit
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
    public let idempotencyKey: String

    public init(
        title: String,
        assignee: String? = nil,
        dependsOn: [String] = [],
        verbatimConstraint: String? = nil,
        status: SessionWorkItemStatus = .open,
        idempotencyKey: String = UUID().uuidString
    ) {
        self.title = title
        self.assignee = assignee
        self.dependsOn = dependsOn
        self.verbatimConstraint = verbatimConstraint
        self.status = status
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

    public static func normalizedOptionalText(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }

    public static func transitionIdempotencyKey(
        sessionId: String,
        workItemId: String,
        expectedRevision: Int,
        status: SessionWorkItemStatus,
        evidenceRef: String?
    ) -> String {
        let normalizedEvidence = normalizedOptionalText(evidenceRef)
        let evidencePart = normalizedEvidence.map { "\($0.utf8.count):\($0)" } ?? "-1:"
        let preimage = "\(sessionId.utf8.count):\(sessionId)|\(workItemId.utf8.count):\(workItemId)|\(expectedRevision)|\(status.rawValue)|\(evidencePart)"
        let hex = SHA256.hash(data: Data(preimage.utf8))
            .prefix(8)
            .map { String(format: "%02x", $0) }
            .joined()
        return "ios-tr-\(expectedRevision)-\(status.rawValue)-\(hex)"
    }

    public static func validateTransition(
        targetStatus: SessionWorkItemStatus?,
        evidenceRef: String?
    ) -> String? {
        if targetStatus == .verifiedDone {
            if normalizedOptionalText(evidenceRef) == nil {
                return "완료로 바꾸려면 확인한 근거를 입력해 주세요."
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
            switch lowered {
            case "work_item_unmet_dependencies",
                 "work_item_terminal_revival_blocked",
                 "work_item_idempotency_conflict",
                 "session_archived":
                return false
            case "work_item_revision_conflict",
                 "revision_conflict",
                 "http_409":
                return true
            default:
                return false
            }
        case .networkFailure(let message):
            return message.contains("HTTP 409")
        default:
            return false
        }
    }

    private static func containsHangul(_ text: String) -> Bool {
        text.unicodeScalars.contains { (0xAC00...0xD7A3).contains($0.value) }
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
                return "읽기 전용 연결에서는 할 일을 바꿀 수 없어요."
            case .networkFailure(let message):
                let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
                return containsHangul(trimmed)
                    ? trimmed
                    : "서버와 연결하지 못했어요. 연결 상태를 확인한 뒤 다시 시도해 주세요."
            case .transportFailure(_, let message):
                let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
                return containsHangul(trimmed)
                    ? trimmed
                    : "연결이 끊겨 요청을 확인하지 못했어요. 연결 상태를 확인한 뒤 다시 시도해 주세요."
            case .serverRefused(let code, let message):
                let lowered = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                switch lowered {
                case "work_item_unmet_dependencies":
                    return "먼저 끝나야 할 일이 아직 남아 있어요. 먼저 할 일을 끝낸 뒤 다시 시도해 주세요."
                case "work_item_terminal_revival_blocked":
                    return "이미 끝냈거나 뺀 할 일은 이 요청으로 다시 열 수 없어요."
                case "work_item_idempotency_conflict":
                    return "같은 요청 번호로 다른 내용이 들어왔어요. 새로고침한 뒤 다시 시도해 주세요."
                case "session_archived":
                    return "보관한 대화나 프로젝트에서는 할 일을 바꿀 수 없어요."
                case "evidence_required_for_completion":
                    return "완료로 바꾸려면 확인한 근거를 입력해 주세요."
                case "provider_checklist_not_completion_evidence":
                    return "AI가 적은 할 일 목록은 완료 근거로 쓸 수 없어요."
                case "work_item_limit_exceeded":
                    return "이 대화에 넣을 수 있는 할 일 개수를 넘었어요."
                case "work_item_not_found":
                    return "할 일을 찾지 못했어요. 새로고침한 뒤 다시 확인해 주세요."
                case "work_item_self_dependency",
                     "work_item_dependency_cycle",
                     "work_item_dependency_not_found",
                     "invalid_work_item_dependencies_too_many":
                    return "먼저 할 일 연결이 올바르지 않아요. 목록을 확인한 뒤 다시 시도해 주세요."
                case "invalid_work_item_title", "invalid_work_item_title_too_long":
                    return "할 일 제목을 확인해 주세요."
                case "invalid_work_item_assignee_too_long":
                    return "담당자 이름이 너무 길어요."
                case "invalid_work_item_constraint_too_long":
                    return "지켜야 할 조건이 너무 길어요."
                case "invalid_work_item_evidence_too_long":
                    return "확인한 근거가 너무 길어요."
                case "mobile_readonly", "readonly_scope", "forbidden":
                    return "읽기 전용 연결 또는 권한 부족으로 할 일을 바꿀 수 없어요."
                default:
                    return UserFacingCopy.refusalMessageKo(
                        code: code,
                        fallback: message.isEmpty ? "서버가 할 일 변경을 거절했어요. 잠시 후 다시 시도해 주세요." : message
                    )
                }
            default:
                let fallback = domainError.userFacingMessageKo.trimmingCharacters(in: .whitespacesAndNewlines)
                return containsHangul(fallback)
                    ? fallback
                    : "할 일 요청을 처리하지 못했어요. 잠시 후 다시 시도해 주세요."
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
