import AgentFlowDomain
import Foundation

private struct PmWorkTaskMutationResponseDTO: Decodable, Sendable {
    let task: PmWorkTask?
}

package final class LivePmWorkTasksClient: PmWorkTasksRepository, Sendable {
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
                code: "mobile_readonly",
                message: "읽기 전용 연결에서는 작업을 멈추거나 이어 갈 수 없어요."
            )
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }

    private static func encodeSegment(_ raw: String, field: String) throws -> String {
        guard raw == raw.trimmingCharacters(in: .whitespacesAndNewlines),
              !raw.contains("/"), !raw.contains("\\"), !raw.contains(".."),
              raw.rangeOfCharacter(from: .controlCharacters) == nil,
              let encoded = RemoteHostProfile.encodePathSegment(raw) else {
            throw DomainError.invalidInput("유효하지 않은 \(field)입니다.")
        }
        return encoded
    }

    public func fetchWorkTasks(sessionId: String) async throws -> PmWorkTasksView {
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        return try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/work-tasks",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
        }
    }

    public func fetchWorkTaskDetail(sessionId: String, taskId: String) async throws -> PmWorkTaskDetail {
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        let encodedTask = try Self.encodeSegment(taskId, field: "taskId")
        return try await execute(write: false) { context in
            try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/work-tasks/\(encodedTask)",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
        }
    }

    public func pauseWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask {
        try await changePause(sessionId: sessionId, taskId: taskId, action: "pause")
    }

    public func resumeWorkTask(sessionId: String, taskId: String) async throws -> PmWorkTask {
        try await changePause(sessionId: sessionId, taskId: taskId, action: "resume")
    }

    public func continuePmTeam(sessionId: String) async throws -> ResumeRecoveryOutcome {
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        let response: ResumeRecoveryResponseDTO = try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/resume-recovery",
                body: EmptyBody(),
                bearerToken: context.token
            )
        }
        return DtoMapper.mapResumeRecoveryOutcome(response, fallbackSessionId: sessionId)
    }

    private func changePause(sessionId: String, taskId: String, action: String) async throws -> PmWorkTask {
        let encodedSession = try Self.encodeSegment(sessionId, field: "sessionId")
        let encodedTask = try Self.encodeSegment(taskId, field: "taskId")
        let dto: PmWorkTaskMutationResponseDTO = try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/work-tasks/\(encodedTask)/\(action)",
                body: EmptyBody(),
                bearerToken: context.token
            )
        }
        guard let task = dto.task else {
            throw DomainError.serverRefused(
                code: "invalid_response",
                message: "작업 상태를 확인하지 못했어요."
            )
        }
        return task
    }
}
