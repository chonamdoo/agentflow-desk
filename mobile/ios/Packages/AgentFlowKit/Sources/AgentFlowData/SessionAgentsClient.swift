import AgentFlowDomain
import Foundation

extension WorkspaceClient {
    package func fetchSessionAgents(
        sessionId: String,
        scope: SessionAgentsScope = .active,
        limit: Int = SessionAgentsContract.defaultLimit,
        cursor: String? = nil
    ) async throws -> SessionAgentsPage {
        let clampedLimit = max(1, min(100, limit))
        return try await execute(write: false) { context in
            let encodedId = try segment(sessionId)
            var queryItems = [
                URLQueryItem(name: "scope", value: scope.rawValue),
                URLQueryItem(name: "limit", value: String(clampedLimit))
            ]
            if let cursor = cursor?.trimmingCharacters(in: .whitespacesAndNewlines), !cursor.isEmpty {
                queryItems.append(URLQueryItem(name: "cursor", value: cursor))
            }
            return try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(encodedId)/agents",
                queryItems: queryItems,
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
        }
    }

    package func sessionAgentsRepository() -> LiveSessionAgentsRepository {
        LiveSessionAgentsRepository(workspace: self)
    }
}

public struct LiveSessionAgentsRepository: SessionAgentsRepository, Sendable {
    private let workspace: WorkspaceClient

    package init(workspace: WorkspaceClient) {
        self.workspace = workspace
    }

    public func fetchSessionAgents(
        sessionId: String,
        scope: SessionAgentsScope,
        limit: Int,
        cursor: String?
    ) async throws -> SessionAgentsPage {
        try await workspace.fetchSessionAgents(
            sessionId: sessionId,
            scope: scope,
            limit: limit,
            cursor: cursor
        )
    }
}
