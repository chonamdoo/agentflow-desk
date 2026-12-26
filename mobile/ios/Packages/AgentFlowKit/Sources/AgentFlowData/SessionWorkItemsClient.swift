import AgentFlowDomain
import Foundation

struct SessionWorkItemDTO: Decodable, Sendable {
    let id: String
    let sessionId: String
    let projectId: String?
    let originTurnSeq: Int
    let title: String
    let assignee: String?
    let dependsOn: [String]?
    let verbatimConstraint: String?
    let status: String
    let evidenceRef: String?
    let revision: Int
    let pinned: Bool?
    let humanProtected: Bool?
    let lastEditor: String?
    let createdAt: String
    let updatedAt: String

    func toDomain() -> SessionWorkItem {
        SessionWorkItem(
            id: id,
            sessionId: sessionId,
            projectId: projectId,
            originTurnSeq: originTurnSeq,
            title: title,
            assignee: assignee,
            dependsOn: dependsOn ?? [],
            verbatimConstraint: verbatimConstraint,
            status: SessionWorkItemStatus(rawValue: status) ?? .open,
            evidenceRef: evidenceRef,
            revision: revision,
            pinned: pinned ?? false,
            humanProtected: humanProtected ?? false,
            lastEditor: lastEditor.map { WorkItemEditor(rawOptional: $0) },
            createdAt: createdAt,
            updatedAt: updatedAt
        )
    }
}

struct SessionWorkItemHistoryEntryDTO: Decodable, Sendable {
    let id: Int
    let sessionId: String
    let workItemId: String
    let revision: Int
    let action: String
    let actor: String
    let fromStatus: String?
    let toStatus: String
    let title: String
    let assignee: String?
    let dependsOn: [String]?
    let verbatimConstraint: String?
    let evidenceRef: String?
    let idempotencyKey: String?
    let createdAt: String

    func toDomain() -> SessionWorkItemHistoryEntry {
        SessionWorkItemHistoryEntry(
            id: id,
            sessionId: sessionId,
            workItemId: workItemId,
            revision: revision,
            action: action,
            actor: actor,
            fromStatus: fromStatus.flatMap(SessionWorkItemStatus.init(rawValue:)),
            toStatus: SessionWorkItemStatus(rawValue: toStatus) ?? .open,
            title: title,
            assignee: assignee,
            dependsOn: dependsOn ?? [],
            verbatimConstraint: verbatimConstraint,
            evidenceRef: evidenceRef,
            idempotencyKey: idempotencyKey,
            createdAt: createdAt
        )
    }
}

struct SessionWorkItemsListResponseDTO: Decodable, Sendable {
    let sessionId: String
    let workItems: [SessionWorkItemDTO]
    let completionAuthority: String?
    let isRunDoneTruth: Bool?

    func toDomain() -> SessionWorkItemsSnapshot {
        SessionWorkItemsSnapshot(
            sessionId: sessionId,
            workItems: workItems.map { $0.toDomain() },
            completionAuthority: completionAuthority ?? "af_run_done",
            isRunDoneTruth: isRunDoneTruth ?? false
        )
    }
}

struct SessionWorkItemMutationResponseDTO: Decodable, Sendable {
    let sessionId: String
    let workItem: SessionWorkItemDTO
    let workItems: [SessionWorkItemDTO]
    let seq: Int?
    let deduplicated: Bool?
    let completionAuthority: String?
    let isRunDoneTruth: Bool?

    func toDomain() -> SessionWorkItemMutationResult {
        SessionWorkItemMutationResult(
            sessionId: sessionId,
            workItem: workItem.toDomain(),
            workItems: workItems.map { $0.toDomain() },
            seq: seq ?? 0,
            deduplicated: deduplicated ?? false,
            completionAuthority: completionAuthority ?? "af_run_done",
            isRunDoneTruth: isRunDoneTruth ?? false
        )
    }
}

struct SessionWorkItemsHistoryResponseDTO: Decodable, Sendable {
    let sessionId: String
    let workItemId: String?
    let workItem: SessionWorkItemDTO?
    let history: [SessionWorkItemHistoryEntryDTO]
    let completionAuthority: String?
    let isRunDoneTruth: Bool?

    func toDomain() -> SessionWorkItemsHistorySnapshot {
        SessionWorkItemsHistorySnapshot(
            sessionId: sessionId,
            workItemId: workItemId,
            workItem: workItem?.toDomain(),
            history: history.map { $0.toDomain() },
            completionAuthority: completionAuthority ?? "af_run_done",
            isRunDoneTruth: isRunDoneTruth ?? false
        )
    }
}

struct CreateSessionWorkItemRequestDTO: Encodable, Sendable {
    let title: String
    let assignee: String?
    let dependsOn: [String]
    let verbatimConstraint: String?
    let status: String
    let expectedRevision: Int?
    let idempotencyKey: String
}

struct TransitionSessionWorkItemRequestDTO: Encodable, Sendable {
    let status: String?
    let evidenceRef: String?
    let title: String?
    let assignee: String?
    let dependsOn: [String]?
    let verbatimConstraint: String?
    let expectedRevision: Int
    let idempotencyKey: String
}

public final class LiveSessionWorkItemsRepository: SessionWorkItemsRepository, Sendable {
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

    private func execute<T: Sendable>(
        write: Bool,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        if let boundHost {
            let context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: write)
            return try await profileStore.executeIsolated(context: context, operation: operation)
        }
        let context = try await profileStore.activeRequestContext()
        if write && context.profile.scope != .standard {
            throw DomainError.serverRefused(
                code: "mobile_readonly",
                message: "읽기 전용 연결에서는 작업 항목을 수정할 수 없습니다."
            )
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }

    private static func encodeSegment(_ raw: String, field: String) throws -> String {
        guard let encoded = RemoteHostProfile.encodePathSegment(raw) else {
            throw DomainError.invalidInput("유효하지 않은 \(field)입니다.")
        }
        return encoded
    }

    public func fetchWorkItems(sessionId: String) async throws -> SessionWorkItemsSnapshot {
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        let dto: SessionWorkItemsListResponseDTO = try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/work-items",
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func createWorkItem(
        sessionId: String,
        input: SessionWorkItemCreateInput
    ) async throws -> SessionWorkItemMutationResult {
        let trimmedTitle = input.title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedTitle.isEmpty else {
            throw DomainError.invalidInput("작업 항목 제목을 입력해 주세요.")
        }
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        let body = CreateSessionWorkItemRequestDTO(
            title: trimmedTitle,
            assignee: input.assignee?.trimmingCharacters(in: .whitespacesAndNewlines),
            dependsOn: input.dependsOn,
            verbatimConstraint: input.verbatimConstraint?.trimmingCharacters(in: .whitespacesAndNewlines),
            status: input.status.rawValue,
            expectedRevision: input.expectedRevision,
            idempotencyKey: input.idempotencyKey
        )
        let dto: SessionWorkItemMutationResponseDTO = try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/work-items",
                body: body,
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func transitionWorkItem(
        sessionId: String,
        workItemId: String,
        input: SessionWorkItemTransitionInput
    ) async throws -> SessionWorkItemMutationResult {
        if let validationError = SessionWorkItemsPolicy.validateTransition(
            targetStatus: input.status,
            evidenceRef: input.evidenceRef
        ) {
            throw DomainError.invalidInput(validationError)
        }
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        let encodedItem = try Self.encodeSegment(workItemId, field: "workItemId")
        let body = TransitionSessionWorkItemRequestDTO(
            status: input.status?.rawValue,
            evidenceRef: input.evidenceRef?.trimmingCharacters(in: .whitespacesAndNewlines),
            title: input.title?.trimmingCharacters(in: .whitespacesAndNewlines),
            assignee: input.assignee?.trimmingCharacters(in: .whitespacesAndNewlines),
            dependsOn: input.dependsOn,
            verbatimConstraint: input.verbatimConstraint?.trimmingCharacters(in: .whitespacesAndNewlines),
            expectedRevision: input.expectedRevision,
            idempotencyKey: input.idempotencyKey
        )
        let dto: SessionWorkItemMutationResponseDTO = try await execute(write: true) { context in
            try await api.patch(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/work-items/\(encodedItem)",
                body: body,
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func fetchHistory(
        sessionId: String,
        workItemId: String?
    ) async throws -> SessionWorkItemsHistorySnapshot {
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        let path: String
        if let workItemId, !workItemId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let encodedItem = try Self.encodeSegment(workItemId, field: "workItemId")
            path = "/api/sessions/\(encodedSession)/work-items/\(encodedItem)/history"
        } else {
            path = "/api/sessions/\(encodedSession)/work-items/history"
        }
        let dto: SessionWorkItemsHistoryResponseDTO = try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: path,
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }
}
