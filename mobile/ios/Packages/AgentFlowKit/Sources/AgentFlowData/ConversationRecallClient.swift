import AgentFlowDomain
import Foundation

private struct RecallSnapshotCapabilitiesDTO: Decodable, Sendable {
    struct CapabilitiesDTO: Decodable, Sendable {
        struct ItemDTO: Decodable, Sendable {
            let state: String?
            let reason: String?
        }
        let schema: Int?
        let items: [String: ItemDTO]?
    }
    let capabilities: CapabilitiesDTO?
}

public final class LiveConversationRecallClient: ConversationRecallClientProtocol, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let boundHost: RemoteHostProfile?

    public init(
        api: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        boundHost: RemoteHostProfile? = nil
    ) {
        self.api = api
        self.profileStore = profileStore
        self.boundHost = boundHost
    }

    public func loadCapabilities() async throws -> ConversationRecallCapabilities {
        try await execute(requireWrite: false) { context in
            let snapshot: RecallSnapshotCapabilitiesDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token,
                classifyRecall: true
            )
            guard let capabilities = snapshot.capabilities,
                  capabilities.schema == ConversationRecallContract.capabilitySchemaVersion else {
                return .oldServer
            }
            let items = capabilities.items ?? [:]
            return ConversationRecallCapabilities(
                schema: capabilities.schema,
                conversationQuote: Self.mapCapabilityStatus(
                    items[ConversationRecallContract.quoteCapabilityId]
                ),
                approvedRecall: Self.mapCapabilityStatus(
                    items[ConversationRecallContract.approvedRecallCapabilityId]
                )
            )
        }
    }

    public func searchOwnerTranscripts(
        query: String,
        projectId: String?,
        sessionId: String?,
        role: String?,
        includeArchived: Bool,
        limit: Int,
        cursor: String?
    ) async throws -> OwnerTranscriptSearchResponse {
        let trimmedQuery = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedQuery.isEmpty, trimmedQuery.count <= ConversationRecallContract.maxQueryChars else {
            throw DomainError.invalidInput("검색어는 1자 이상 200자 이하로 입력해 주세요.")
        }
        let clampedLimit = min(max(1, limit), ConversationRecallContract.maxSearchLimit)
        var queryItems: [URLQueryItem] = [
            URLQueryItem(name: "q", value: trimmedQuery),
            URLQueryItem(name: "speaker", value: ConversationRecallContract.speakerOwner),
            URLQueryItem(name: "includeArchived", value: includeArchived ? "true" : "false"),
            URLQueryItem(name: "limit", value: String(clampedLimit))
        ]
        if let projectId = Self.normalizedOptionalId(projectId) {
            queryItems.append(URLQueryItem(name: "projectId", value: projectId))
        }
        if let sessionId = Self.normalizedOptionalId(sessionId) {
            queryItems.append(URLQueryItem(name: "sessionId", value: sessionId))
        }
        if let role = role?.trimmingCharacters(in: .whitespacesAndNewlines), !role.isEmpty {
            guard ConversationRecallContract.allowedSearchRoles.contains(role) else {
                throw DomainError.invalidInput("지원하지 않는 세션 역할 필터입니다.")
            }
            queryItems.append(URLQueryItem(name: "role", value: role))
        }
        if let cursor = cursor?.trimmingCharacters(in: .whitespacesAndNewlines), !cursor.isEmpty {
            queryItems.append(URLQueryItem(name: "cursor", value: cursor))
        }
        return try await execute(requireWrite: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/search/transcripts",
                queryItems: queryItems,
                bearerToken: context.token,
                classifyRecall: true
            )
        }
    }

    public func fetchItemSource(sessionId: String, itemId: String) async throws -> OwnerItemSource {
        let encodedSession = try Self.encodePathSegment(sessionId, label: "세션")
        let encodedItem = try Self.encodePathSegment(itemId, label: "메시지")
        return try await execute(requireWrite: false) { context in
            let source: OwnerItemSource = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/items/\(encodedItem)/source",
                bearerToken: context.token,
                classifyRecall: true
            )
            guard source.sessionId == sessionId.trimmingCharacters(in: .whitespacesAndNewlines),
                  source.itemId == itemId.trimmingCharacters(in: .whitespacesAndNewlines),
                  source.contentRevision >= 1,
                  ConversationRecallPolicy.isValidSha256Hex(source.contentSha256) else {
                throw DomainError.networkFailure("원문 응답의 식별자 또는 원문 판 정보가 올바르지 않습니다.")
            }
            return source
        }
    }

    public func listMemories(
        projectId: String?,
        excludeMemoryIds: [String]
    ) async throws -> RecallMemoryListResponse {
        guard excludeMemoryIds.count <= ConversationRecallContract.maxExcludeMemoryIds else {
            throw DomainError.invalidInput("제외할 기억은 최대 64개까지 선택할 수 있습니다.")
        }
        var normalizedExcludes: [String] = []
        for raw in excludeMemoryIds {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard ConversationRecallPolicy.isValidMemoryId(trimmed) else {
                throw DomainError.invalidInput("유효하지 않은 기억 식별자입니다.")
            }
            normalizedExcludes.append(trimmed)
        }
        var queryItems: [URLQueryItem] = []
        if let projectId = Self.normalizedOptionalId(projectId) {
            queryItems.append(URLQueryItem(name: "projectId", value: projectId))
        }
        if !normalizedExcludes.isEmpty {
            let uniqueSorted = Array(Set(normalizedExcludes)).sorted()
            queryItems.append(
                URLQueryItem(name: "excludeMemoryIds", value: uniqueSorted.joined(separator: ","))
            )
        }
        return try await execute(requireWrite: true) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/recall/memories",
                queryItems: queryItems,
                bearerToken: context.token,
                classifyRecall: true
            )
        }
    }

    public func getMemory(memoryId: String) async throws -> RecallMemoryResponse {
        let trimmed = memoryId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard ConversationRecallPolicy.isValidMemoryId(trimmed) else {
            throw DomainError.invalidInput("유효하지 않은 기억 식별자입니다.")
        }
        let encodedMemory = try Self.encodePathSegment(trimmed, label: "기억")
        return try await execute(requireWrite: true) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/recall/memories/\(encodedMemory)",
                bearerToken: context.token,
                classifyRecall: true
            )
        }
    }

    public func approveMemory(
        _ request: ApproveRecallMemoryRequest
    ) async throws -> ApproveRecallMemoryResponse {
        let trimmedSession = request.sessionId.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedItem = request.itemId.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedSha = request.contentSha256.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedSession.isEmpty,
              !trimmedItem.isEmpty,
              request.contentRevision >= 1,
              ConversationRecallPolicy.isValidSha256Hex(trimmedSha) else {
            throw DomainError.invalidInput("승인할 원문의 식별자와 원문 판 정보를 확인해 주세요.")
        }
        if let supersedesId = request.supersedesId,
           !ConversationRecallPolicy.isValidMemoryId(supersedesId) {
            throw DomainError.invalidInput("대체 대상 기억 식별자가 올바르지 않습니다.")
        }
        let normalizedRequest = ApproveRecallMemoryRequest(
            sessionId: trimmedSession,
            itemId: trimmedItem,
            contentRevision: request.contentRevision,
            contentSha256: trimmedSha,
            pinned: request.pinned,
            supersedesId: request.supersedesId?.trimmingCharacters(in: .whitespacesAndNewlines),
            targetKind: request.targetKind ?? ConversationRecallContract.targetKindNewSession
        )
        return try await execute(requireWrite: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/recall/memories",
                body: normalizedRequest,
                bearerToken: context.token,
                classifyRecall: true
            )
        }
    }

    public func revokeMemory(memoryId: String) async throws -> RevokeRecallMemoryResponse {
        let trimmed = memoryId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard ConversationRecallPolicy.isValidMemoryId(trimmed) else {
            throw DomainError.invalidInput("유효하지 않은 기억 식별자입니다.")
        }
        let encodedMemory = try Self.encodePathSegment(trimmed, label: "기억")
        return try await execute(requireWrite: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/recall/memories/\(encodedMemory)/revoke",
                body: EmptyBody(),
                bearerToken: context.token,
                classifyRecall: true
            )
        }
    }

    public func listAudit(limit: Int) async throws -> RecallAuditListResponse {
        let clampedLimit = max(1, limit)
        return try await execute(requireWrite: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/recall/audit",
                queryItems: [URLQueryItem(name: "limit", value: String(clampedLimit))],
                bearerToken: context.token,
                classifyRecall: true
            )
        }
    }

    private func execute<T: Sendable>(
        requireWrite: Bool,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context: HostRequestContext
        if let boundHost {
            context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: requireWrite)
        } else {
            let active = try await profileStore.activeRequestContext()
            if requireWrite && active.profile.scope != .standard {
                throw DomainError.serverRefused(
                    code: "forbidden",
                    message: "읽기 전용 연결에서는 승인 기억 조회나 변경을 할 수 없습니다."
                )
            }
            context = active
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }

    private static func mapCapabilityStatus(
        _ item: RecallSnapshotCapabilitiesDTO.CapabilitiesDTO.ItemDTO?
    ) -> ConversationRecallCapabilityStatus {
        guard let item else { return .unavailable(reason: "disabled") }
        if item.state == "available" {
            return .available
        }
        return .unavailable(reason: item.reason)
    }

    private static func normalizedOptionalId(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty,
              trimmed.count <= ConversationRecallContract.maxIdentifierChars else {
            return nil
        }
        return trimmed
    }

    private static func encodePathSegment(_ raw: String, label: String) throws -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let encoded = RemoteHostProfile.encodePathSegment(trimmed), !encoded.isEmpty else {
            throw DomainError.invalidInput("유효하지 않은 \(label) 식별자입니다.")
        }
        return encoded
    }
}

extension WorkspaceClient {
    package func conversationRecallClient() -> LiveConversationRecallClient {
        LiveConversationRecallClient(api: api, profileStore: profiles, boundHost: host)
    }
}
