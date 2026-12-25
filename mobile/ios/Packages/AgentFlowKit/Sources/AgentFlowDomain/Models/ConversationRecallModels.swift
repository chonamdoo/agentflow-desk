import Foundation

public enum ConversationRecallContract {
    public static let capabilitySchemaVersion = 1
    public static let quoteCapabilityId = "sessions.conversation_quote"
    public static let approvedRecallCapabilityId = "sessions.approved_recall"
    public static let speakerOwner = "owner"
    public static let targetKindNewSession = "new_session"
    public static let visibilityPrivateSession = "private_session"
    public static let visibilitySharedRoom = "shared_room"
    public static let maxQuoteRefs = 8
    public static let maxQuoteBytes = 16 * 1024
    public static let maxExcludeMemoryIds = 64
    public static let maxQueryChars = 200
    public static let maxIdentifierChars = 200
    public static let defaultSearchLimit = 20
    public static let maxSearchLimit = 100
    public static let defaultAuditLimit = 50
    public static let allowedSearchRoles: Set<String> = ["pm", "agent", "orchestrator"]
}

public enum ConversationRecallCapabilityStatus: Sendable, Equatable, Hashable {
    case available
    case unavailable(reason: String?)
    case oldServer

    public var isAvailable: Bool {
        if case .available = self { return true }
        return false
    }

    public var blockReason: ConversationRecallBlockReason? {
        switch self {
        case .available:
            return nil
        case .oldServer:
            return .oldServer
        case .unavailable(let reason):
            return ConversationRecallBlockReason.fromCapabilityReason(reason)
        }
    }
}

public struct ConversationRecallCapabilities: Sendable, Equatable, Hashable {
    public let schema: Int?
    public let conversationQuote: ConversationRecallCapabilityStatus
    public let approvedRecall: ConversationRecallCapabilityStatus

    public init(
        schema: Int? = nil,
        conversationQuote: ConversationRecallCapabilityStatus = .oldServer,
        approvedRecall: ConversationRecallCapabilityStatus = .oldServer
    ) {
        self.schema = schema
        self.conversationQuote = conversationQuote
        self.approvedRecall = approvedRecall
    }

    public static let oldServer = ConversationRecallCapabilities()

    public static let allAvailable = ConversationRecallCapabilities(
        schema: ConversationRecallContract.capabilitySchemaVersion,
        conversationQuote: .available,
        approvedRecall: .available
    )

    public var isQuoteAvailable: Bool {
        schema == ConversationRecallContract.capabilitySchemaVersion && conversationQuote.isAvailable
    }

    public var isApprovedRecallAvailable: Bool {
        schema == ConversationRecallContract.capabilitySchemaVersion && approvedRecall.isAvailable
    }
}

public struct OwnerTranscriptSearchHit: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let sessionId: String
    public let threadId: String
    public let itemId: String
    public let anchorItemId: String
    public let kind: String
    public let speakerOrigin: String
    public let projectId: String?
    public let visibilityScope: String
    public let snippet: String
    public let createdAt: String

    public var id: String { "\(sessionId)::\(itemId)" }

    public var visibilityLabelKo: String {
        ConversationRecallPolicy.visibilityLabelKo(visibilityScope)
    }

    public var authorLabelKo: String {
        ConversationRecallPolicy.authorLabelKo(speakerOrigin)
    }

    public init(
        sessionId: String,
        threadId: String,
        itemId: String,
        anchorItemId: String,
        kind: String,
        speakerOrigin: String,
        projectId: String?,
        visibilityScope: String,
        snippet: String,
        createdAt: String
    ) {
        self.sessionId = sessionId
        self.threadId = threadId
        self.itemId = itemId
        self.anchorItemId = anchorItemId
        self.kind = kind
        self.speakerOrigin = speakerOrigin
        self.projectId = projectId
        self.visibilityScope = visibilityScope
        self.snippet = snippet
        self.createdAt = createdAt
    }
}

public struct OwnerTranscriptSearchResponse: Codable, Sendable, Equatable, Hashable {
    public let query: String
    public let hits: [OwnerTranscriptSearchHit]
    public let nextCursor: String?

    public init(query: String, hits: [OwnerTranscriptSearchHit], nextCursor: String?) {
        self.query = query
        self.hits = hits
        self.nextCursor = nextCursor
    }
}

public struct QuoteRef: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let sessionId: String
    public let itemId: String
    public let contentRevision: Int
    public let contentSha256: String

    public var id: String { "\(sessionId)::\(itemId)" }

    public init(
        sessionId: String,
        itemId: String,
        contentRevision: Int,
        contentSha256: String
    ) {
        self.sessionId = sessionId
        self.itemId = itemId
        self.contentRevision = contentRevision
        self.contentSha256 = contentSha256
    }
}

public struct OwnerItemSource: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let sessionId: String
    public let threadId: String
    public let itemId: String
    public let kind: String
    public let speakerOrigin: String
    public let projectId: String?
    public let visibilityScope: String
    public let contentRevision: Int
    public let contentSha256: String
    public let text: String
    public let createdAt: String
    public let updatedAt: String

    public var id: String { "\(sessionId)::\(itemId)" }

    public var quoteRef: QuoteRef {
        QuoteRef(
            sessionId: sessionId,
            itemId: itemId,
            contentRevision: contentRevision,
            contentSha256: contentSha256
        )
    }

    public var isPrivateSession: Bool {
        visibilityScope == ConversationRecallContract.visibilityPrivateSession
    }

    public var isSharedRoom: Bool {
        visibilityScope == ConversationRecallContract.visibilitySharedRoom
    }

    public var visibilityLabelKo: String {
        ConversationRecallPolicy.visibilityLabelKo(visibilityScope)
    }

    public var authorLabelKo: String {
        ConversationRecallPolicy.authorLabelKo(speakerOrigin)
    }

    public func matchesRevision(of ref: QuoteRef) -> Bool {
        sessionId == ref.sessionId
            && itemId == ref.itemId
            && contentRevision == ref.contentRevision
            && contentSha256 == ref.contentSha256
    }

    public func matchesRevision(of memory: RecallMemory) -> Bool {
        sessionId == memory.sourceSessionId
            && itemId == memory.sourceItemId
            && contentRevision == memory.contentRevision
            && contentSha256 == memory.contentSha256
    }

    public init(
        sessionId: String,
        threadId: String,
        itemId: String,
        kind: String,
        speakerOrigin: String,
        projectId: String?,
        visibilityScope: String,
        contentRevision: Int,
        contentSha256: String,
        text: String,
        createdAt: String,
        updatedAt: String
    ) {
        self.sessionId = sessionId
        self.threadId = threadId
        self.itemId = itemId
        self.kind = kind
        self.speakerOrigin = speakerOrigin
        self.projectId = projectId
        self.visibilityScope = visibilityScope
        self.contentRevision = contentRevision
        self.contentSha256 = contentSha256
        self.text = text
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }
}

public struct AttachedQuoteDraft: Sendable, Equatable, Hashable, Identifiable {
    public let ref: QuoteRef
    public let previewText: String
    public let speakerOrigin: String
    public let projectId: String?
    public let visibilityScope: String
    public let createdAt: String
    public let hostId: String
    public let sessionTitle: String?

    public var id: String { ref.id }

    public var visibilityLabelKo: String {
        ConversationRecallPolicy.visibilityLabelKo(visibilityScope)
    }

    public var authorLabelKo: String {
        ConversationRecallPolicy.authorLabelKo(speakerOrigin)
    }

    public init(
        ref: QuoteRef,
        previewText: String,
        speakerOrigin: String,
        projectId: String?,
        visibilityScope: String,
        createdAt: String,
        hostId: String,
        sessionTitle: String? = nil
    ) {
        self.ref = ref
        self.previewText = previewText
        self.speakerOrigin = speakerOrigin
        self.projectId = projectId
        self.visibilityScope = visibilityScope
        self.createdAt = createdAt
        self.hostId = hostId
        self.sessionTitle = sessionTitle
    }

    public init(source: OwnerItemSource, hostId: String, sessionTitle: String? = nil) {
        self.init(
            ref: source.quoteRef,
            previewText: source.text,
            speakerOrigin: source.speakerOrigin,
            projectId: source.projectId,
            visibilityScope: source.visibilityScope,
            createdAt: source.createdAt,
            hostId: hostId,
            sessionTitle: sessionTitle
        )
    }
}

public enum RecallMemoryStatus: String, Codable, Sendable, Equatable, Hashable, CaseIterable {
    case active
    case revoked
    case superseded
    case invalidated

    public var labelKo: String {
        switch self {
        case .active: return "사용 중"
        case .revoked: return "철회됨"
        case .superseded: return "대체됨"
        case .invalidated: return "무효"
        }
    }
}

public struct RecallMemory: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let memoryId: String
    public let approvedBy: String
    public let sourceSessionId: String
    public let sourceItemId: String
    public let contentRevision: Int
    public let contentSha256: String
    public let projectId: String?
    public let targetKind: String
    public let visibilityScope: String
    public let pinned: Bool
    public let approvedAt: String
    public let status: RecallMemoryStatus
    public let supersedesId: String?
    public let statusReason: String?
    public let updatedAt: String

    public var id: String { memoryId }

    public var isActive: Bool {
        status == .active
    }

    public var visibilityLabelKo: String {
        ConversationRecallPolicy.visibilityLabelKo(visibilityScope)
    }

    public init(
        memoryId: String,
        approvedBy: String,
        sourceSessionId: String,
        sourceItemId: String,
        contentRevision: Int,
        contentSha256: String,
        projectId: String?,
        targetKind: String,
        visibilityScope: String,
        pinned: Bool,
        approvedAt: String,
        status: RecallMemoryStatus,
        supersedesId: String?,
        statusReason: String?,
        updatedAt: String
    ) {
        self.memoryId = memoryId
        self.approvedBy = approvedBy
        self.sourceSessionId = sourceSessionId
        self.sourceItemId = sourceItemId
        self.contentRevision = contentRevision
        self.contentSha256 = contentSha256
        self.projectId = projectId
        self.targetKind = targetKind
        self.visibilityScope = visibilityScope
        self.pinned = pinned
        self.approvedAt = approvedAt
        self.status = status
        self.supersedesId = supersedesId
        self.statusReason = statusReason
        self.updatedAt = updatedAt
    }
}

public struct RecallSkippedMemory: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let memoryId: String
    public let reasonCode: String

    public var id: String { "\(memoryId)::\(reasonCode)" }

    public var reasonLabelKo: String {
        ConversationRecallPolicy.skippedReasonLabelKo(reasonCode)
    }

    public init(memoryId: String, reasonCode: String) {
        self.memoryId = memoryId
        self.reasonCode = reasonCode
    }
}

public struct RecallNextSessionPlan: Codable, Sendable, Equatable, Hashable {
    public let memoryIds: [String]
    public let skipped: [RecallSkippedMemory]
    public let totalBytes: Int

    public init(memoryIds: [String], skipped: [RecallSkippedMemory], totalBytes: Int) {
        self.memoryIds = memoryIds
        self.skipped = skipped
        self.totalBytes = totalBytes
    }
}

public struct RecallMemoryListResponse: Codable, Sendable, Equatable, Hashable {
    public let items: [RecallMemory]
    public let nextSession: RecallNextSessionPlan?

    public init(items: [RecallMemory], nextSession: RecallNextSessionPlan?) {
        self.items = items
        self.nextSession = nextSession
    }
}

public struct ApproveRecallMemoryRequest: Codable, Sendable, Equatable, Hashable {
    public let sessionId: String
    public let itemId: String
    public let contentRevision: Int
    public let contentSha256: String
    public let pinned: Bool?
    public let supersedesId: String?
    public let targetKind: String?

    public init(
        sessionId: String,
        itemId: String,
        contentRevision: Int,
        contentSha256: String,
        pinned: Bool? = nil,
        supersedesId: String? = nil,
        targetKind: String? = ConversationRecallContract.targetKindNewSession
    ) {
        self.sessionId = sessionId
        self.itemId = itemId
        self.contentRevision = contentRevision
        self.contentSha256 = contentSha256
        self.pinned = pinned
        self.supersedesId = supersedesId
        self.targetKind = targetKind
    }

    public init(
        source: OwnerItemSource,
        pinned: Bool = false,
        supersedesId: String? = nil
    ) {
        self.init(
            sessionId: source.sessionId,
            itemId: source.itemId,
            contentRevision: source.contentRevision,
            contentSha256: source.contentSha256,
            pinned: pinned,
            supersedesId: supersedesId,
            targetKind: ConversationRecallContract.targetKindNewSession
        )
    }
}

public struct ApproveRecallMemoryResponse: Codable, Sendable, Equatable, Hashable {
    public let memory: RecallMemory
    public let duplicate: Bool
    public let supersededId: String?

    public init(memory: RecallMemory, duplicate: Bool, supersededId: String?) {
        self.memory = memory
        self.duplicate = duplicate
        self.supersededId = supersededId
    }
}

public struct RecallMemoryResponse: Codable, Sendable, Equatable, Hashable {
    public let memory: RecallMemory

    public init(memory: RecallMemory) {
        self.memory = memory
    }
}

public struct RevokeRecallMemoryResponse: Codable, Sendable, Equatable, Hashable {
    public let memory: RecallMemory
    public let alreadyRevoked: Bool

    public init(memory: RecallMemory, alreadyRevoked: Bool) {
        self.memory = memory
        self.alreadyRevoked = alreadyRevoked
    }
}

public struct RecallAuditEntry: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let auditId: String
    public let actor: String
    public let action: String
    public let sourceSessionId: String?
    public let sourceItemId: String?
    public let memoryId: String?
    public let targetSessionId: String?
    public let clientMessageId: String?
    public let at: String
    public let decision: String
    public let reasonCode: String?

    public var id: String { auditId }

    public var actionLabelKo: String {
        ConversationRecallPolicy.auditActionLabelKo(action)
    }

    public var decisionLabelKo: String {
        ConversationRecallPolicy.auditDecisionLabelKo(decision)
    }

    public init(
        auditId: String,
        actor: String,
        action: String,
        sourceSessionId: String?,
        sourceItemId: String?,
        memoryId: String?,
        targetSessionId: String?,
        clientMessageId: String?,
        at: String,
        decision: String,
        reasonCode: String?
    ) {
        self.auditId = auditId
        self.actor = actor
        self.action = action
        self.sourceSessionId = sourceSessionId
        self.sourceItemId = sourceItemId
        self.memoryId = memoryId
        self.targetSessionId = targetSessionId
        self.clientMessageId = clientMessageId
        self.at = at
        self.decision = decision
        self.reasonCode = reasonCode
    }
}

public struct RecallAuditListResponse: Codable, Sendable, Equatable, Hashable {
    public let items: [RecallAuditEntry]

    public init(items: [RecallAuditEntry]) {
        self.items = items
    }
}

public struct ConversationRecallApiError: Error, LocalizedError, Sendable, Equatable, Hashable {
    public let statusCode: Int
    public let code: String
    public let message: String
    public let capability: String?
    public let reason: String?

    public init(
        statusCode: Int,
        code: String,
        message: String,
        capability: String? = nil,
        reason: String? = nil
    ) {
        self.statusCode = statusCode
        self.code = code
        self.message = message
        self.capability = capability
        self.reason = reason
    }

    public var errorDescription: String? {
        ConversationRecallPolicy.classifyError(self).userFacingMessageKo
    }
}

public enum ConversationRecallBlockReason: Error, LocalizedError, Sendable, Equatable, Hashable {
    case checking
    case offline
    case unauthorized
    case oldServer
    case featureDisabled
    case notBuilt
    case unsupportedPlatform
    case missingDependency
    case readonly
    case revisionChanged
    case hostContextChanged
    case sourceRevisionMismatch
    case sourceItemNotFound
    case approvalRevoked
    case idempotencyKeyConflict
    case crossScopeRecallForbidden
    case recallBudgetExceeded
    case recallPermissionDenied
    case recallMemoryNotFound
    case requestFailed(String?)

    public static func fromCapabilityReason(_ raw: String?) -> ConversationRecallBlockReason {
        switch raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "not_built":
            return .notBuilt
        case "unsupported_platform":
            return .unsupportedPlatform
        case "missing_dependency":
            return .missingDependency
        default:
            return .featureDisabled
        }
    }

    public var errorDescription: String? {
        userFacingMessageKo
    }

    public var userFacingMessageKo: String {
        switch self {
        case .checking:
            return "서버 기능을 확인하는 중입니다."
        case .offline:
            return "서버와 연결이 끊겨 확인할 수 없습니다."
        case .unauthorized:
            return "다시 로그인해야 합니다."
        case .oldServer:
            return "이 서버는 이 기능을 지원하지 않습니다(구형 서버)."
        case .featureDisabled:
            return "서버에서 이 기능이 꺼져 있습니다."
        case .notBuilt:
            return "이 서버에는 이 기능이 포함되어 있지 않습니다."
        case .unsupportedPlatform:
            return "이 플랫폼에서는 지원하지 않습니다."
        case .missingDependency:
            return "서버에 필요한 구성 요소가 없습니다."
        case .readonly:
            return "읽기 전용 연결에서는 인용 전송이나 승인 기억 조회·변경을 할 수 없습니다."
        case .revisionChanged, .sourceRevisionMismatch:
            return "원문이 바뀌었습니다. 원문을 다시 확인하고 선택해 주세요."
        case .hostContextChanged:
            return "연결된 Desk 호스트나 프로젝트가 바뀌어 선택을 초기화했습니다."
        case .sourceItemNotFound:
            return "원문이 삭제됐거나 찾을 수 없습니다."
        case .approvalRevoked:
            return "승인이 철회됐습니다."
        case .idempotencyKeyConflict:
            return "같은 요청 키로 다른 내용을 보냈습니다. 새로 다시 보내 주세요."
        case .crossScopeRecallForbidden:
            return "다른 프로젝트나 공개 범위로는 가져갈 수 없습니다."
        case .recallBudgetExceeded:
            return "인용 또는 기억 한도(16KiB · 최대 8건)를 넘었습니다. 줄여서 다시 선택해 주세요."
        case .recallPermissionDenied:
            return "이 원문을 사용할 권한이 없습니다."
        case .recallMemoryNotFound:
            return "승인한 기억을 찾을 수 없습니다."
        case .requestFailed(let detail):
            let trimmed = detail?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return trimmed.isEmpty ? "요청을 처리하지 못했습니다." : trimmed
        }
    }
}

public enum ConversationRecallGate: Sendable, Equatable, Hashable {
    case allowed(capabilityId: String)
    case blocked(ConversationRecallBlockReason)

    public var isAllowed: Bool {
        if case .allowed = self { return true }
        return false
    }

    public var blockReason: ConversationRecallBlockReason? {
        if case .blocked(let reason) = self { return reason }
        return nil
    }
}

public enum ConversationRecallPolicy {
    public static func isValidSha256Hex(_ raw: String) -> Bool {
        raw.count == 64 && raw.utf8.allSatisfy { byte in
            (byte >= 48 && byte <= 57) || (byte >= 97 && byte <= 102)
        }
    }

    public static func isValidMemoryId(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= ConversationRecallContract.maxIdentifierChars else {
            return false
        }
        return trimmed.unicodeScalars.allSatisfy { scalar in
            let v = scalar.value
            return (v >= 48 && v <= 57)
                || (v >= 65 && v <= 90)
                || (v >= 97 && v <= 122)
                || v == 45
                || v == 95
        }
    }

    public static func canonicalizeQuoteRefs(_ refs: [QuoteRef]) -> [QuoteRef] {
        var seen: Set<String> = []
        var result: [QuoteRef] = []
        for ref in refs {
            let sid = ref.sessionId.trimmingCharacters(in: .whitespacesAndNewlines)
            let iid = ref.itemId.trimmingCharacters(in: .whitespacesAndNewlines)
            let sha = ref.contentSha256.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !sid.isEmpty,
                  !iid.isEmpty,
                  ref.contentRevision >= 1,
                  isValidSha256Hex(sha) else {
                continue
            }
            let key = "\(sid)::\(iid)"
            if seen.insert(key).inserted {
                result.append(
                    QuoteRef(
                        sessionId: sid,
                        itemId: iid,
                        contentRevision: ref.contentRevision,
                        contentSha256: sha
                    )
                )
            }
            if result.count == ConversationRecallContract.maxQuoteRefs {
                break
            }
        }
        return result
    }

    public static func sendableExcludeMemoryIds(
        excluded: Set<String>,
        plannedIds: [String]
    ) -> [String] {
        guard !excluded.isEmpty, !plannedIds.isEmpty else { return [] }
        let plannedSet = Set(plannedIds)
        return Array(
            excluded
                .filter { plannedSet.contains($0) && isValidMemoryId($0) }
                .sorted()
                .prefix(ConversationRecallContract.maxExcludeMemoryIds)
        )
    }

    public static func validateExcludeMemoryIds(_ ids: [String]) throws -> [String] {
        guard ids.count <= ConversationRecallContract.maxExcludeMemoryIds else {
            throw DomainError.invalidInput("제외할 기억은 최대 64개까지 선택할 수 있습니다.")
        }
        var seen: Set<String> = []
        for raw in ids {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard isValidMemoryId(trimmed) else {
                throw DomainError.invalidInput("유효하지 않은 기억 식별자가 포함되어 있어 요청을 중단했습니다.")
            }
            seen.insert(trimmed)
        }
        return seen.sorted()
    }

    public static func validatedSendableExcludeMemoryIds(
        excluded: Set<String>,
        plannedIds: [String]
    ) throws -> [String] {
        let validated = try validateExcludeMemoryIds(Array(excluded))
        guard !validated.isEmpty, !plannedIds.isEmpty else { return [] }
        let plannedSet = Set(plannedIds)
        return validated.filter { plannedSet.contains($0) }
    }

    public static func isRecallSpecificErrorCode(
        code: String?,
        capability: String?
    ) -> Bool {
        guard let rawCode = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !rawCode.isEmpty else {
            return false
        }
        if rawCode == "capability_unavailable" {
            return capability == ConversationRecallContract.quoteCapabilityId
                || capability == ConversationRecallContract.approvedRecallCapabilityId
        }
        return recallSpecificCodes.contains(rawCode)
    }

    public static func evaluateQuoteGate(
        capabilities: ConversationRecallCapabilities?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        forWrite: Bool
    ) -> ConversationRecallGate {
        if requiresRepair {
            return .blocked(.unauthorized)
        }
        if !isConnected || scope == nil {
            return .blocked(.offline)
        }
        if forWrite && scope != .standard {
            return .blocked(.readonly)
        }
        guard let capabilities else {
            return .blocked(.checking)
        }
        if capabilities.isQuoteAvailable {
            return .allowed(capabilityId: ConversationRecallContract.quoteCapabilityId)
        }
        return .blocked(capabilities.conversationQuote.blockReason ?? .oldServer)
    }

    public static func evaluateApprovedRecallGate(
        capabilities: ConversationRecallCapabilities?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?
    ) -> ConversationRecallGate {
        if requiresRepair {
            return .blocked(.unauthorized)
        }
        if !isConnected || scope == nil {
            return .blocked(.offline)
        }
        if scope != .standard {
            return .blocked(.readonly)
        }
        guard let capabilities else {
            return .blocked(.checking)
        }
        if capabilities.isApprovedRecallAvailable {
            return .allowed(capabilityId: ConversationRecallContract.approvedRecallCapabilityId)
        }
        return .blocked(capabilities.approvedRecall.blockReason ?? .oldServer)
    }

    public static func isRecallSendError(
        _ error: Error,
        sentQuotes: Bool,
        sentExcludes: Bool
    ) -> Bool {
        guard sentQuotes || sentExcludes else { return false }
        if let apiError = error as? ConversationRecallApiError {
            if apiError.code == "capability_unavailable" {
                return (sentQuotes && apiError.capability == ConversationRecallContract.quoteCapabilityId)
                    || (sentExcludes && apiError.capability == ConversationRecallContract.approvedRecallCapabilityId)
            }
            return recallSpecificCodes.contains(apiError.code)
        }
        if let domainError = error as? DomainError {
            if case .serverRefused(let code, _) = domainError {
                return recallSpecificCodes.contains(code) || code == "capability_unavailable"
            }
        }
        return false
    }

    public static func classifyError(_ error: Error) -> ConversationRecallBlockReason {
        if let apiError = error as? ConversationRecallApiError {
            if apiError.statusCode == 401 || apiError.code == "unauthorized" {
                return .unauthorized
            }
            if apiError.code == "capability_unavailable" {
                return ConversationRecallBlockReason.fromCapabilityReason(apiError.reason)
            }
            return classifyCode(apiError.code, fallbackMessage: apiError.message)
        }
        if let domainError = error as? DomainError {
            switch domainError {
            case .unauthorized:
                return .unauthorized
            case .noActiveProfile, .transportFailure:
                return .offline
            case .serverRefused(let code, let message):
                return classifyCode(code, fallbackMessage: message)
            case .networkFailure(let message):
                return .requestFailed(message)
            case .invalidInput(let message):
                return .requestFailed(message)
            case .actionForbiddenOnMobile:
                return .readonly
            case .biometricRequired, .biometricFailed, .approvalExpired, .keychainLocked:
                return .requestFailed(domainError.userFacingMessageKo)
            }
        }
        return .requestFailed(UserFacingCopy.errorMessageKo(error))
    }

    public static func classifyCode(
        _ code: String,
        fallbackMessage: String? = nil
    ) -> ConversationRecallBlockReason {
        switch code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "unauthorized", "sign_in_required":
            return .unauthorized
        case "capability_unavailable":
            return .featureDisabled
        case "forbidden", "mobile_readonly", "mobile_scope_denied", "readonly_scope":
            return .readonly
        case "source_revision_mismatch":
            return .sourceRevisionMismatch
        case "source_item_not_found":
            return .sourceItemNotFound
        case "approval_revoked":
            return .approvalRevoked
        case "idempotency_key_conflict":
            return .idempotencyKeyConflict
        case "cross_scope_recall_forbidden":
            return .crossScopeRecallForbidden
        case "recall_budget_exceeded":
            return .recallBudgetExceeded
        case "recall_permission_denied":
            return .recallPermissionDenied
        case "recall_memory_not_found":
            return .recallMemoryNotFound
        case "http_404", "not_found":
            return .oldServer
        default:
            return .requestFailed(fallbackMessage)
        }
    }

    public static func visibilityLabelKo(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case ConversationRecallContract.visibilityPrivateSession:
            return "개인 대화"
        case ConversationRecallContract.visibilitySharedRoom:
            return "공유 방"
        default:
            return raw.isEmpty ? "알 수 없음" : raw
        }
    }

    public static func authorLabelKo(_ raw: String) -> String {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case ConversationRecallContract.speakerOwner:
            return "나(소유자)"
        default:
            return raw.isEmpty ? "작성자 미확인" : raw
        }
    }

    public static func skippedReasonLabelKo(_ code: String) -> String {
        switch code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "excluded_this_request":
            return "이번에는 뺌"
        case "quoted_this_request":
            return "이번만 인용과 중복"
        case "duplicate_content":
            return "같은 내용 중복"
        case "recall_budget_exceeded":
            return "예산 초과"
        case "source_revision_mismatch":
            return "원문 변경됨"
        case "source_item_not_found":
            return "원문 없음"
        case "approval_revoked":
            return "철회됨"
        case "approval_superseded":
            return "대체됨"
        case "approval_invalidated":
            return "무효 처리됨"
        case "cross_scope_recall_forbidden":
            return "범위 불일치"
        case "recall_permission_denied":
            return "권한 없음"
        case "not_first_delivery":
            return "첫 전달 아님"
        case "memory_fallback_withheld":
            return "대체 실행 보류"
        default:
            return code
        }
    }

    public static func auditActionLabelKo(_ action: String) -> String {
        switch action.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "search_owner": return "내 지시 검색"
        case "source_read": return "원문 조회"
        case "one_shot_quote": return "이번만 인용"
        case "memory_approve": return "기억 승인"
        case "memory_supersede": return "기억 대체"
        case "memory_revoke": return "기억 철회"
        case "memory_recall_plan": return "새 대화 회상 계획"
        case "memory_recall_deliver": return "새 대화 회상 전달"
        case "audit_read": return "감사 기록 조회"
        default: return action
        }
    }

    public static func auditDecisionLabelKo(_ decision: String) -> String {
        switch decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "allow": return "허용"
        case "deny": return "거절"
        case "revoke": return "철회"
        case "invalidate": return "무효"
        default: return decision
        }
    }

    private static let recallSpecificCodes: Set<String> = [
        "source_revision_mismatch",
        "source_item_not_found",
        "approval_revoked",
        "idempotency_key_conflict",
        "cross_scope_recall_forbidden",
        "recall_budget_exceeded",
        "recall_permission_denied",
        "recall_memory_not_found"
    ]
}

public protocol ConversationRecallClientProtocol: Sendable {
    func loadCapabilities() async throws -> ConversationRecallCapabilities
    func searchOwnerTranscripts(
        query: String,
        projectId: String?,
        sessionId: String?,
        role: String?,
        includeArchived: Bool,
        limit: Int,
        cursor: String?
    ) async throws -> OwnerTranscriptSearchResponse
    func fetchItemSource(sessionId: String, itemId: String) async throws -> OwnerItemSource
    func listMemories(
        projectId: String?,
        excludeMemoryIds: [String]
    ) async throws -> RecallMemoryListResponse
    func getMemory(memoryId: String) async throws -> RecallMemoryResponse
    func approveMemory(_ request: ApproveRecallMemoryRequest) async throws -> ApproveRecallMemoryResponse
    func revokeMemory(memoryId: String) async throws -> RevokeRecallMemoryResponse
    func listAudit(limit: Int) async throws -> RecallAuditListResponse
}

public extension ConversationRecallClientProtocol {
    func searchOwnerTranscripts(
        query: String,
        projectId: String? = nil,
        sessionId: String? = nil,
        role: String? = nil,
        includeArchived: Bool = true,
        limit: Int = ConversationRecallContract.defaultSearchLimit,
        cursor: String? = nil
    ) async throws -> OwnerTranscriptSearchResponse {
        try await searchOwnerTranscripts(
            query: query,
            projectId: projectId,
            sessionId: sessionId,
            role: role,
            includeArchived: includeArchived,
            limit: limit,
            cursor: cursor
        )
    }

    func listMemories(
        projectId: String? = nil,
        excludeMemoryIds: [String] = []
    ) async throws -> RecallMemoryListResponse {
        try await listMemories(projectId: projectId, excludeMemoryIds: excludeMemoryIds)
    }

    func listAudit(
        limit: Int = ConversationRecallContract.defaultAuditLimit
    ) async throws -> RecallAuditListResponse {
        try await listAudit(limit: limit)
    }
}
