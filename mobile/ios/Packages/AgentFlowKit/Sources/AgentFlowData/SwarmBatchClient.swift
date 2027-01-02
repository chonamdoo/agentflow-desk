import AgentFlowDomain
import Foundation

struct SwarmPlanCompositionDTO: Decodable, Sendable {
    let selector: String
    let label: String
    let disposition: String?
    let sha256: String

    func toDomain() -> SwarmPlanComposition {
        SwarmPlanComposition(
            selector: selector,
            label: label,
            disposition: disposition,
            sha256: sha256
        )
    }
}

struct SwarmPlanWarningDTO: Decodable, Sendable {
    let code: String
    let message: String
    let unblock: String?

    func toDomain() -> SwarmPlanWarning {
        let target = unblock
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .flatMap { $0.isEmpty ? nil : PmWorkTaskUnblockTarget(rawValue: $0) }
        return SwarmPlanWarning(code: code, message: message, unblock: target)
    }
}

struct SwarmPlanSliceBlockedDTO: Decodable, Sendable {
    let code: String
    let message: String

    func toDomain() -> SwarmPlanSliceBlocked {
        SwarmPlanSliceBlocked(code: code, message: message)
    }
}

struct SwarmPlanSliceDTO: Decodable, Sendable {
    let ref: String
    let sliceId: String?
    let attemptCount: Int?
    let state: String?
    let status: String?
    let task: String?
    let ownedPaths: [String]?
    let acceptanceCommand: String?
    let provider: String?
    let model: String?
    let effort: String?
    let composition: SwarmPlanCompositionDTO?
    let retryable: Bool?
    let completion: String?
    let startable: Bool?
    let blocked: SwarmPlanSliceBlockedDTO?

    func toDomain() -> SwarmPlanSlice {
        let resolvedState = state ?? "proposed"
        return SwarmPlanSlice(
            ref: ref,
            sliceId: sliceId ?? ref,
            attemptCount: attemptCount ?? 0,
            task: task ?? "",
            ownedPaths: ownedPaths ?? [],
            acceptanceCommand: acceptanceCommand ?? "",
            provider: provider ?? "",
            model: model ?? "",
            effort: effort,
            composition: composition?.toDomain(),
            state: resolvedState,
            status: status ?? resolvedState,
            retryable: retryable ?? false,
            completion: completion,
            startable: startable,
            blocked: blocked?.toDomain()
        )
    }
}

struct SwarmPlanBatchDTO: Decodable, Sendable {
    let batchId: String
    let planSha: String
    let previousPlanSha: String?
    let state: String
    let baseOid: String?
    let boardAvailable: Bool?
    let slices: [SwarmPlanSliceDTO]?
    let warnings: [SwarmPlanWarningDTO]?

    func toDomain() -> SwarmPlanBatch {
        SwarmPlanBatch(
            batchId: batchId,
            planSha: planSha,
            previousPlanSha: previousPlanSha,
            state: state,
            baseOid: baseOid ?? "",
            boardAvailable: boardAvailable,
            slices: (slices ?? []).map { $0.toDomain() },
            warnings: (warnings ?? []).map { $0.toDomain() }
        )
    }
}

struct SwarmPlanBatchListDTO: Decodable, Sendable {
    let batches: [SwarmPlanBatchDTO]
}

struct SwarmPlanSliceOutcomeDTO: Decodable, Sendable {
    let sliceId: String
    let state: String
    let afRunId: String?

    func toDomain() -> SwarmPlanSliceOutcome {
        SwarmPlanSliceOutcome(sliceId: sliceId, state: state, afRunId: afRunId)
    }
}

struct SwarmPlanDispatchErrorDTO: Decodable, Sendable {
    let code: String
    let message: String

    func toDomain() -> SwarmPlanDispatchError {
        SwarmPlanDispatchError(code: code, message: message)
    }
}

struct SwarmPlanDecisionDTO: Decodable, Sendable {
    let slices: [SwarmPlanSliceOutcomeDTO]?
    let dispatchError: SwarmPlanDispatchErrorDTO?

    func toDomain() -> SwarmPlanDecisionResult {
        SwarmPlanDecisionResult(
            slices: (slices ?? []).map { $0.toDomain() },
            dispatchError: dispatchError?.toDomain()
        )
    }
}

struct SwarmPlanRetryDTO: Decodable, Sendable {
    let slices: [SwarmPlanSliceOutcomeDTO]?
    let retried: [SwarmPlanSliceOutcomeDTO]?
    let preserved: [SwarmPlanSliceOutcomeDTO]?
    let unknown: [SwarmPlanSliceOutcomeDTO]?
    let excludedCancelled: [SwarmPlanSliceOutcomeDTO]?
    let dispatchError: SwarmPlanDispatchErrorDTO?

    func toDomain() -> SwarmPlanRetryResult {
        SwarmPlanRetryResult(
            slices: (slices ?? []).map { $0.toDomain() },
            retried: (retried ?? []).map { $0.toDomain() },
            preserved: (preserved ?? []).map { $0.toDomain() },
            unknown: (unknown ?? []).map { $0.toDomain() },
            excludedCancelled: (excludedCancelled ?? []).map { $0.toDomain() },
            dispatchError: dispatchError?.toDomain()
        )
    }
}

struct SwarmPlanApproveRequestDTO: Encodable, Sendable {
    let planSha: String
    let compositionsShown: Bool
}

struct SwarmPlanRejectRequestDTO: Encodable, Sendable {
    let planSha: String
}

struct SwarmPlanRetryRequestDTO: Encodable, Sendable {
    let planSha: String
    let sliceRefs: [String]?
}

struct SwarmPlanReviseSliceRequestDTO: Encodable, Sendable {
    let ref: String
    let task: String
    let ownedPaths: [String]
    let acceptanceCommand: String
    let provider: String
    let model: String
    let effort: SwarmPlanOptionalEdit
    let composition: SwarmPlanOptionalEdit

    enum CodingKeys: String, CodingKey {
        case ref
        case task
        case ownedPaths
        case acceptanceCommand
        case provider
        case model
        case effort
        case composition
    }

    init(_ edit: SwarmPlanSliceEdit) {
        self.ref = edit.ref
        self.task = edit.task
        self.ownedPaths = edit.ownedPaths
        self.acceptanceCommand = edit.acceptanceCommand
        self.provider = edit.provider
        self.model = edit.model
        self.effort = edit.effort
        self.composition = edit.composition
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(ref, forKey: .ref)
        try container.encode(task, forKey: .task)
        try container.encode(ownedPaths, forKey: .ownedPaths)
        try container.encode(acceptanceCommand, forKey: .acceptanceCommand)
        try container.encode(provider, forKey: .provider)
        try container.encode(model, forKey: .model)
        switch effort {
        case .keep:
            break
        case .clear:
            try container.encodeNil(forKey: .effort)
        case .set(let value):
            try container.encode(value, forKey: .effort)
        }
        switch composition {
        case .keep:
            break
        case .clear:
            try container.encodeNil(forKey: .composition)
        case .set(let value):
            try container.encode(value, forKey: .composition)
        }
    }
}

struct SwarmPlanReviseRequestDTO: Encodable, Sendable {
    let planSha: String
    let baseOid: String?
    let slices: [SwarmPlanReviseSliceRequestDTO]
}

package final class LiveSwarmBatchClient: SwarmBatchRepository, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let boundHost: RemoteHostProfile?

    package init(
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
                code: "forbidden",
                message: "읽기 전용 연결이라 계획을 바꿀 수 없어요."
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

    public func listBatches(
        projectId: String,
        state: String = "all",
        limit: Int = 20
    ) async throws -> [SwarmPlanBatch] {
        let encodedProject = try Self.encodeSegment(projectId, field: "projectId")
        let clampedLimit = max(1, min(limit, 100))
        let dto: SwarmPlanBatchListDTO = try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProject)/swarm/batches",
                queryItems: [
                    URLQueryItem(name: "state", value: state),
                    URLQueryItem(name: "limit", value: String(clampedLimit)),
                ],
                bearerToken: context.token
            )
        }
        return dto.batches.map { $0.toDomain() }
    }

    public func inspectBatch(projectId: String, batchId: String) async throws -> SwarmPlanBatch {
        let encodedProject = try Self.encodeSegment(projectId, field: "projectId")
        let encodedBatch = try Self.encodeSegment(batchId, field: "batchId")
        let dto: SwarmPlanBatchDTO = try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProject)/swarm/batches/\(encodedBatch)",
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func approveBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        compositionsShown: Bool
    ) async throws -> SwarmPlanDecisionResult {
        let encodedProject = try Self.encodeSegment(projectId, field: "projectId")
        let encodedBatch = try Self.encodeSegment(batchId, field: "batchId")
        let body = SwarmPlanApproveRequestDTO(
            planSha: planSha,
            compositionsShown: compositionsShown
        )
        let dto: SwarmPlanDecisionDTO = try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProject)/swarm/batches/\(encodedBatch)/approve",
                body: body,
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func rejectBatch(
        projectId: String,
        batchId: String,
        planSha: String
    ) async throws -> SwarmPlanDecisionResult {
        let encodedProject = try Self.encodeSegment(projectId, field: "projectId")
        let encodedBatch = try Self.encodeSegment(batchId, field: "batchId")
        let body = SwarmPlanRejectRequestDTO(planSha: planSha)
        let dto: SwarmPlanDecisionDTO = try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProject)/swarm/batches/\(encodedBatch)/reject",
                body: body,
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func reviseBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        baseOid: String?,
        slices: [SwarmPlanSliceEdit]
    ) async throws -> SwarmPlanBatch {
        let encodedProject = try Self.encodeSegment(projectId, field: "projectId")
        let encodedBatch = try Self.encodeSegment(batchId, field: "batchId")
        let body = SwarmPlanReviseRequestDTO(
            planSha: planSha,
            baseOid: baseOid,
            slices: slices.map(SwarmPlanReviseSliceRequestDTO.init)
        )
        let dto: SwarmPlanBatchDTO = try await execute(write: true) { context in
            try await api.patch(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProject)/swarm/batches/\(encodedBatch)",
                body: body,
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func retryBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        sliceRefs: [String]?
    ) async throws -> SwarmPlanRetryResult {
        let encodedProject = try Self.encodeSegment(projectId, field: "projectId")
        let encodedBatch = try Self.encodeSegment(batchId, field: "batchId")
        let body = SwarmPlanRetryRequestDTO(planSha: planSha, sliceRefs: sliceRefs)
        let dto: SwarmPlanRetryDTO = try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProject)/swarm/batches/\(encodedBatch)/retry",
                body: body,
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }
}
