import AgentFlowDomain
import Foundation

private struct ReviewSnapshotEnvelopeDTO: Decodable, Sendable {
    struct CapabilitiesDTO: Decodable, Sendable {
        struct ItemDTO: Decodable, Sendable {
            let state: String?
        }
        let schema: Int?
        let items: [String: ItemDTO]?
    }

    struct ProjectDTO: Decodable, Sendable {
        let id: String
        let name: String
        let archivedAt: String?
    }

    struct AfHoldDTO: Decodable, Sendable {
        let mode: String?
    }

    struct AfProjectDTO: Decodable, Sendable {
        let id: String
        let hold: AfHoldDTO?
    }

    struct AfRunReviewSlotDTO: Decodable, Sendable {
        let reviewer: String
        let verdict: String?
    }

    struct AfRunReviewDTO: Decodable, Sendable {
        let slots: [AfRunReviewSlotDTO]?
    }

    struct AfRunDTO: Decodable, Sendable {
        let project: String?
        let review: AfRunReviewDTO?
    }

    struct AfStateDTO: Decodable, Sendable {
        let projects: [AfProjectDTO]?
        let runs: [AfRunDTO]?
        let hold: AfHoldDTO?
    }

    let capabilities: CapabilitiesDTO?
    let projects: [ProjectDTO]?
    let af: AfStateDTO?
}

private struct ReviewProviderAccountsResponseDTO: Decodable, Sendable {
    struct QuotaWindowDTO: Decodable, Sendable {
        let provider: String
        let accountId: String?
        let windowId: String
        let status: String
        let usedPercent: Double?
        let resetsAt: FlexibleTimestamp?
        let windowMinutes: Int?
        let stale: Bool?
    }

    struct QuotaSnapshotDTO: Decodable, Sendable {
        let windows: [QuotaWindowDTO]?
    }

    struct StatusDTO: Decodable, Sendable {
        let authState: String?
        let quotaSnapshot: QuotaSnapshotDTO?
    }

    struct EnvelopeDTO: Decodable, Sendable {
        let id: String?
        let account: ProviderAccountDetailDTO?
        let status: StatusDTO?
    }

    let accounts: [EnvelopeDTO]?
}

public final class LiveReviewConfigClient: ReviewConfigClientProtocol, Sendable {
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

    public func loadWorkspaceContext() async throws -> ReviewWorkspaceContext {
        try await execute(write: false) { context in
            let snapshot: ReviewSnapshotEnvelopeDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token
            )
            try await profileStore.verifyContextActive(context)

            let parallelAvailable = snapshot.capabilities?.schema == 1
                && snapshot.capabilities?.items?[ReviewConfigContract.capabilityId]?.state == "available"

            let activeProjects = (snapshot.projects ?? []).filter { $0.archivedAt == nil }
            let projectNameById = Dictionary(activeProjects.map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
            let projects: [ReviewProjectOption] = {
                if let afProjects = snapshot.af?.projects, !afProjects.isEmpty {
                    return afProjects.map { afProject in
                        ReviewProjectOption(
                            id: afProject.id,
                            name: projectNameById[afProject.id] ?? afProject.id,
                            held: afProject.hold != nil
                        )
                    }
                }
                return activeProjects.map { project in
                    ReviewProjectOption(id: project.id, name: project.name, held: false)
                }
            }()

            let globalHeld = snapshot.af?.hold != nil
            var runSlotsByProject: [String: [ReviewRunSlotSignal]] = [:]
            for run in snapshot.af?.runs ?? [] {
                guard let projectId = run.project, !projectId.isEmpty,
                      let slots = run.review?.slots, !slots.isEmpty else { continue }
                runSlotsByProject[projectId, default: []].append(
                    contentsOf: slots.map { ReviewRunSlotSignal(reviewer: $0.reviewer, verdict: $0.verdict) }
                )
            }

            guard parallelAvailable else {
                return ReviewWorkspaceContext(
                    parallelReviewAvailable: false,
                    projects: projects,
                    globalHeld: globalHeld,
                    accounts: [],
                    rateWindows: [],
                    activeRunSlotsByProject: runSlotsByProject
                )
            }

            let accountsDto = try await OptionalRead.value {
                try await api.get(
                    baseURL: context.profile.baseURL,
                    path: "/api/provider-accounts",
                    bearerToken: context.token
                ) as ReviewProviderAccountsResponseDTO
            }
            try await profileStore.verifyContextActive(context)

            let limitsDto = try await OptionalRead.value {
                try await api.get(
                    baseURL: context.profile.baseURL,
                    path: "/api/usage/limits",
                    bearerToken: context.token
                ) as UsageLimitsDTO
            }
            try await profileStore.verifyContextActive(context)

            let formatter = ISO8601DateFormatter()
            let accounts: [ReviewAccountRecord] = (accountsDto?.accounts ?? []).compactMap { envelope in
                guard let detail = envelope.account else { return nil }
                let resolvedId = (detail.id?.isEmpty == false ? detail.id : envelope.id) ?? ""
                guard !resolvedId.isEmpty,
                      let providerKind = detail.providerKind, !providerKind.isEmpty else { return nil }
                let windows = (envelope.status?.quotaSnapshot?.windows ?? []).map { window in
                    ReviewRateLimitWindow(
                        provider: window.provider,
                        accountId: window.accountId,
                        windowId: window.windowId,
                        status: window.status,
                        usedPercent: window.usedPercent,
                        resetsAt: window.resetsAt?.date.map { formatter.string(from: $0) },
                        windowMinutes: window.windowMinutes,
                        stale: window.stale ?? false
                    )
                }
                return ReviewAccountRecord(
                    id: resolvedId,
                    providerKind: providerKind,
                    label: (detail.label?.isEmpty == false ? detail.label : nil) ?? resolvedId,
                    enabled: detail.enabled ?? true,
                    archivedAt: detail.archivedAt,
                    authState: envelope.status?.authState,
                    quotaWindows: windows
                )
            }

            let rateWindows: [ReviewRateLimitWindow] = (limitsDto?.windows ?? []).map { window in
                ReviewRateLimitWindow(
                    provider: window.provider,
                    accountId: window.accountId,
                    windowId: window.windowId,
                    status: window.status,
                    usedPercent: window.usedPercent,
                    resetsAt: window.resetsAt?.date.map { formatter.string(from: $0) },
                    windowMinutes: window.windowMinutes,
                    stale: window.stale ?? false
                )
            }

            return ReviewWorkspaceContext(
                parallelReviewAvailable: true,
                projects: projects,
                globalHeld: globalHeld,
                accounts: accounts,
                rateWindows: rateWindows,
                activeRunSlotsByProject: runSlotsByProject
            )
        }
    }

    public func fetchReviewStatus(projectId: String, refresh: Bool) async throws -> ReviewStatus {
        let trimmed = projectId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw DomainError.invalidInput("프로젝트를 선택해 주세요.")
        }
        return try await execute(write: false) { context in
            var queryItems = [URLQueryItem(name: "projectId", value: trimmed)]
            if refresh {
                queryItems.append(URLQueryItem(name: "refresh", value: "1"))
            }
            return try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/af/review/status",
                queryItems: queryItems,
                bearerToken: context.token
            )
        }
    }

    public func updateReviewConfig(_ request: UpdateReviewPolicyRequest) async throws -> ReviewMutationResponse {
        let trimmed = request.projectId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw DomainError.invalidInput("프로젝트를 선택해 주세요.")
        }
        guard !request.policy.slots.isEmpty else {
            throw DomainError.invalidInput("리뷰어 슬롯은 1개 이상 필요합니다.")
        }
        return try await execute(write: true) { context in
            let response: ReviewMutationResponse = try await api.put(
                baseURL: context.profile.baseURL,
                path: "/api/af/review/config",
                body: request,
                bearerToken: context.token
            )
            guard response.ok else {
                throw DomainError.networkFailure("서버가 리뷰 정책 저장을 확인하지 못했습니다.")
            }
            return response
        }
    }

    public func setReviewFloor(_ request: UpdateReviewFloorRequest) async throws -> ReviewMutationResponse {
        let trimmed = request.projectId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw DomainError.invalidInput("프로젝트를 선택해 주세요.")
        }
        guard request.confirm else {
            throw DomainError.invalidInput("독립 승인 하한을 변경하려면 확인이 필요합니다.")
        }
        return try await execute(write: true) { context in
            let response: ReviewMutationResponse = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/af/review/floor",
                body: request,
                bearerToken: context.token
            )
            guard response.ok else {
                throw DomainError.networkFailure("서버가 승인 하한 변경을 확인하지 못했습니다.")
            }
            return response
        }
    }

    private func execute<T: Sendable>(
        write: Bool,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context: HostRequestContext
        if let boundHost {
            context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: write)
        } else {
            let active = try await profileStore.activeRequestContext()
            if write && active.profile.scope != .standard {
                throw DomainError.serverRefused(
                    code: "mobile_readonly",
                    message: "읽기 전용 연결에서는 변경할 수 없습니다."
                )
            }
            context = active
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }
}

extension WorkspaceClient {
    package func reviewConfigClient() -> LiveReviewConfigClient {
        LiveReviewConfigClient(api: api, profileStore: profiles, boundHost: host)
    }
}
