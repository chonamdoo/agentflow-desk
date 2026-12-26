import AgentFlowDomain
import Foundation

struct StarterIssueItemDTO: Decodable, Sendable {
    let repo: String
    let number: Int
    let title: String
    let state: String
    let reasonKind: StarterIssueReasonKind
    let lastActivityAt: String
    let latestSessionId: String?
    let latestSessionTitle: String?
    let linkedSessionCount: Int
    let linkSource: StarterIssueLinkSource

    func toDomain() -> StarterIssueItem {
        StarterIssueItem(
            repo: repo,
            number: number,
            title: title,
            state: state,
            reasonKind: reasonKind,
            lastActivityAt: lastActivityAt,
            latestSessionId: latestSessionId,
            latestSessionTitle: latestSessionTitle,
            linkedSessionCount: linkedSessionCount,
            linkSource: linkSource
        )
    }
}

struct StarterIssuesListResponseDTO: Decodable, Sendable {
    let status: StarterIssuesStatus
    let repo: String?
    let syncedAt: String?
    let staleAfterSec: Int
    let items: [StarterIssueItemDTO]

    func toDomain() -> StarterIssuesListResult {
        StarterIssuesListResult(
            status: status,
            repo: repo,
            syncedAt: syncedAt,
            staleAfterSec: staleAfterSec,
            items: items.map { $0.toDomain() }
        )
    }
}

struct StarterIssueRevalidationResponseDTO: Decodable, Sendable {
    let valid: Bool
    let status: StarterIssueRevalidationStatus
    let repo: String?
    let number: Int
    let syncedAt: String?
    let staleAfterSec: Int
    let item: StarterIssueItemDTO?

    func toDomain() -> StarterIssueRevalidationResult {
        StarterIssueRevalidationResult(
            valid: valid,
            status: status,
            repo: repo,
            number: number,
            syncedAt: syncedAt,
            staleAfterSec: staleAfterSec,
            item: item?.toDomain()
        )
    }
}

public final class LiveStarterIssuesRepository: StarterIssuesRepository, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore

    public init(api: AgentFlowAPIClient, profileStore: RemoteProfileStore) {
        self.api = api
        self.profileStore = profileStore
    }

    public func fetchStarterIssues(
        projectId: String,
        limit: Int = StarterIssuesContract.defaultLimit
    ) async throws -> StarterIssuesListResult {
        let encodedProjectId = try Self.encodeProjectSegment(projectId)
        let clampedLimit = min(max(1, limit), StarterIssuesContract.maxLimit)
        let dto: StarterIssuesListResponseDTO = try await profileStore.executeIsolated { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(encodedProjectId)/starter-issues",
                queryItems: [URLQueryItem(name: "limit", value: String(clampedLimit))],
                bearerToken: context.token
            )
        }
        return dto.toDomain()
    }

    public func revalidateStarterIssue(
        projectId: String,
        number: Int,
        expectedRepo: String?,
        forSend: Bool
    ) async throws -> StarterIssueRevalidationResult {
        let context = try await profileStore.activeRequestContext()
        return try await revalidateStarterIssue(
            projectId: projectId,
            number: number,
            expectedRepo: expectedRepo,
            forSend: forSend,
            context: context
        )
    }

    func revalidateStarterIssue(
        projectId: String,
        number: Int,
        expectedRepo: String?,
        forSend: Bool,
        context: HostRequestContext
    ) async throws -> StarterIssueRevalidationResult {
        let encodedProjectId = try Self.encodeProjectSegment(projectId)
        guard number > 0 else {
            throw DomainError.invalidInput("이슈 번호는 양의 정수여야 합니다.")
        }
        try await profileStore.verifyContextActive(context)
        if forSend && context.profile.scope != .standard {
            throw DomainError.serverRefused(
                code: "readonly_scope",
                message: "읽기 전용 연결에서는 새 대화를 시작하거나 전송할 수 없습니다."
            )
        }
        var queryItems: [URLQueryItem] = []
        if forSend {
            queryItems.append(URLQueryItem(name: "forSend", value: "true"))
        }
        if let repo = expectedRepo?.trimmingCharacters(in: .whitespacesAndNewlines), !repo.isEmpty {
            queryItems.append(URLQueryItem(name: "repo", value: repo))
        }
        let dto: StarterIssueRevalidationResponseDTO = try await profileStore.executeIsolated(context: context) { active in
            try await api.get(
                baseURL: active.profile.baseURL,
                path: "/api/projects/\(encodedProjectId)/starter-issues/\(number)",
                queryItems: queryItems,
                bearerToken: active.token
            )
        }
        guard dto.number == number else {
            throw DomainError.networkFailure("이슈 재검증 응답 번호가 요청과 일치하지 않습니다.")
        }
        return dto.toDomain()
    }

    public func revalidateForSend(
        ref: StarterIssueRef,
        draftText: String,
        attachmentCount: Int
    ) async -> StarterPreSendDecision {
        do {
            let context = try await profileStore.activeRequestContext()
            guard context.profile.id == ref.hostId else {
                return StarterIssuesDraftPolicy.blockPreSend(
                    reason: .hostContextChanged,
                    draftText: draftText,
                    attachmentCount: attachmentCount
                )
            }
            let result = try await revalidateStarterIssue(
                projectId: ref.projectId,
                number: ref.number,
                expectedRepo: ref.repo,
                forSend: true,
                context: context
            )
            return StarterIssuesDraftPolicy.evaluatePreSendRevalidation(
                result: result,
                expectedRef: ref,
                draftText: draftText,
                attachmentCount: attachmentCount
            )
        } catch let domainError as DomainError {
            let reason = StarterIssuesDraftPolicy.classifyError(domainError, forSend: true)
            return StarterIssuesDraftPolicy.blockPreSend(
                reason: reason,
                draftText: draftText,
                attachmentCount: attachmentCount
            )
        } catch {
            return StarterIssuesDraftPolicy.blockPreSend(
                reason: .transportOrDecodeFailure(UserFacingCopy.errorMessageKo(error)),
                draftText: draftText,
                attachmentCount: attachmentCount
            )
        }
    }

    static func encodeProjectSegment(_ raw: String) throws -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.contains("/"),
              !trimmed.contains("\\"),
              !trimmed.contains("\0"),
              trimmed != ".",
              !trimmed.contains("..") else {
            throw DomainError.invalidInput("유효하지 않은 프로젝트 식별자입니다.")
        }
        var allowed = CharacterSet.urlPathAllowed
        allowed.remove(charactersIn: "/?#%")
        guard let encoded = trimmed.addingPercentEncoding(withAllowedCharacters: allowed), !encoded.isEmpty else {
            throw DomainError.invalidInput("프로젝트 식별자를 인코딩할 수 없습니다.")
        }
        return encoded
    }
}
