import AgentFlowDomain
import CryptoKit
import Foundation

public final class LiveHostModeRepository: HostModeRepository, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore

    public init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore) {
        self.apiClient = apiClient
        self.profileStore = profileStore
    }

    private func activeContext() async throws -> (profile: RemoteHostProfile, token: String?) {
        guard let profile = await profileStore.activeProfile() else {
            throw DomainError.noActiveProfile
        }
        return (profile, await profileStore.bearerToken(for: profile.id))
    }

    public func fetchHostStatus() async throws -> HostStatus {
        let (profile, token) = try await activeContext()
        let dto: HostStatusResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/host/status",
            bearerToken: token
        )
        return try QaDtoMapper.mapHostStatus(dto)
    }

    public func resumeHost() async throws -> HostResumeResponse {
        let (profile, token) = try await activeContext()
        let dto: HostResumeResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/host/resume",
            body: EmptyBody(),
            bearerToken: token
        )
        return try QaDtoMapper.mapHostResume(dto)
    }
}

public final class LiveQaRepository: QaRepository, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let artifactGate: BoundedConcurrencyGate

    public init(
        apiClient: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        artifactGate: BoundedConcurrencyGate = BoundedConcurrencyGate()
    ) {
        self.apiClient = apiClient
        self.profileStore = profileStore
        self.artifactGate = artifactGate
    }

    private func activeContext() async throws -> (profile: RemoteHostProfile, token: String?) {
        guard let profile = await profileStore.activeProfile() else {
            throw DomainError.noActiveProfile
        }
        return (profile, await profileStore.bearerToken(for: profile.id))
    }

    private func encodedSegment(_ value: String, field: String) throws -> String {
        guard let encoded = RemoteHostProfile.encodePathSegment(value) else {
            throw DomainError.invalidInput("잘못된 \(field) 값입니다.")
        }
        return encoded
    }

    public func fetchQaNodes() async throws -> QaNodesSnapshot {
        let (profile, token) = try await activeContext()
        let dto: QaNodesListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/qa/nodes",
            bearerToken: token
        )
        return QaDtoMapper.mapNodesSnapshot(dto)
    }

    public func fetchQaRequests(projectId: String?, afRun: String?) async throws -> [QaRequest] {
        let (profile, token) = try await activeContext()
        var queryItems: [URLQueryItem] = []
        if let projectId, !projectId.isEmpty {
            queryItems.append(URLQueryItem(name: "projectId", value: projectId))
        }
        if let afRun, !afRun.isEmpty {
            queryItems.append(URLQueryItem(name: "afRun", value: afRun))
        }
        let dto: QaRequestListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/qa/requests",
            queryItems: queryItems,
            bearerToken: token
        )
        return try dto.requests.map(QaDtoMapper.mapRequest)
    }

    public func fetchQaRequest(requestId: String) async throws -> QaRequest {
        let (profile, token) = try await activeContext()
        let encodedRequest = try encodedSegment(requestId, field: "requestId")
        let dto: QaRequestDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/qa/requests/\(encodedRequest)",
            bearerToken: token
        )
        return try QaDtoMapper.mapRequest(dto)
    }

    public func approveQaRequest(requestId: String, expectedPayloadSha256: String) async throws -> QaRequest {
        let (profile, token) = try await activeContext()
        let encodedRequest = try encodedSegment(requestId, field: "requestId")
        let dto: QaRequestDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/qa/requests/\(encodedRequest)/approve",
            body: ApproveQaRequestBodyDTO(expectedPayloadSha256: expectedPayloadSha256),
            bearerToken: token
        )
        return try QaDtoMapper.mapRequest(dto)
    }

    public func discardQaRequest(requestId: String) async throws -> QaRequest {
        let (profile, token) = try await activeContext()
        let encodedRequest = try encodedSegment(requestId, field: "requestId")
        let dto: QaRequestDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/qa/requests/\(encodedRequest)/discard",
            body: EmptyBody(),
            bearerToken: token
        )
        return try QaDtoMapper.mapRequest(dto)
    }

    public func cancelQaAttempt(requestId: String, platform: QaPlatform, attempt: Int) async throws -> QaAttempt {
        guard attempt > 0 else {
            throw DomainError.invalidInput("잘못된 attempt 값입니다.")
        }
        let (profile, token) = try await activeContext()
        let encodedRequest = try encodedSegment(requestId, field: "requestId")
        let dto: QaAttemptDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/qa/requests/\(encodedRequest)/jobs/\(platform.rawValue)/\(attempt)/cancel",
            body: EmptyBody(),
            bearerToken: token
        )
        return try QaDtoMapper.mapAttempt(dto)
    }

    public func rerunQaPlatform(requestId: String, platform: QaPlatform) async throws -> QaAttempt {
        let (profile, token) = try await activeContext()
        let encodedRequest = try encodedSegment(requestId, field: "requestId")
        let dto: QaAttemptDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/qa/requests/\(encodedRequest)/jobs/\(platform.rawValue)/rerun",
            body: EmptyBody(),
            bearerToken: token
        )
        return try QaDtoMapper.mapAttempt(dto)
    }

    public func fetchQaArtifactData(
        requestId: String,
        platform: QaPlatform,
        attempt: Int,
        artifact: QaArtifact
    ) async throws -> Data {
        guard attempt > 0 else {
            throw DomainError.invalidInput("잘못된 attempt 값입니다.")
        }
        let (profile, token) = try await activeContext()
        let encodedRequest = try encodedSegment(requestId, field: "requestId")
        let encodedArtifact = try encodedSegment(artifact.artifactId, field: "artifactId")
        let client = apiClient
        let (data, response) = try await artifactGate.withPermit {
            try await client.getData(
                baseURL: profile.baseURL,
                path: "/api/qa/requests/\(encodedRequest)/jobs/\(platform.rawValue)/\(attempt)/artifacts/\(encodedArtifact)",
                bearerToken: token,
                accept: artifact.isImage ? "image/*" : "*/*"
            )
        }
        let actual = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        let served = response.value(forHTTPHeaderField: "X-Content-SHA256")?.lowercased()
        guard actual == artifact.sha256.lowercased(), served == nil || served == actual else {
            throw DomainError.networkFailure("증거 해시가 기록과 달라 표시하지 않습니다.")
        }
        return data
    }
}

/// Persists the last opened `(afRun, requestId, platform, attempt)` locally for background/disconnect resume.
public struct QaResumeAnchorStore: Sendable {
    private let key = "agentflow.qa.resumeAnchor.v1"

    public init() {}

    public func load() -> QaResumeAnchor? {
        guard let data = UserDefaults.standard.data(forKey: key) else { return nil }
        return try? JSONDecoder().decode(QaResumeAnchor.self, from: data)
    }

    public func save(_ anchor: QaResumeAnchor) {
        if let data = try? JSONEncoder().encode(anchor) {
            UserDefaults.standard.set(data, forKey: key)
        }
    }

    public func clear() {
        UserDefaults.standard.removeObject(forKey: key)
    }
}
