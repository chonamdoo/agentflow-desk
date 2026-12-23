import AgentFlowDomain
import Foundation

package struct ProjectOpenList: Decodable, Sendable {
    package struct Connection: Decodable, Sendable {
        let connected: Bool
        let message: String?
    }

    package struct Sync: Decodable, Sendable {
        let lastSyncAt: String?
        let lastError: String?
    }

    package struct Row: Decodable, Sendable {
        let state: String
    }

    let connection: Connection
    let sync: Sync?
    let issues: [Row]?
    let prs: [Row]?

    static let requestLimit = 500

    package func count(_ kind: ProjectOpenKind, repositoryKnown: Bool) throws -> ProjectOpenCount {
        guard let rows = kind == .issues ? issues : prs else {
            throw DomainError.invalidInput("서버 응답 형식을 확인할 수 없습니다. 다시 불러오세요.")
        }
        return ProjectOpenCount.resolve(
            states: rows.map(\.state),
            connected: connection.connected,
            connectionMessage: connection.message,
            lastSyncAt: sync?.lastSyncAt,
            lastError: sync?.lastError,
            repositoryKnown: repositoryKnown
        )
    }
}

extension WorkspaceClient {
    package func openCount(_ projectId: String, kind: ProjectOpenKind, repositoryKnown: Bool) async throws -> ProjectOpenCount {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        return try await profiles.executeIsolated(context: context) { context in
            guard let project = RemoteHostProfile.encodePathSegment(projectId) else {
                throw DomainError.invalidInput("대상을 확인하세요.")
            }
            let list: ProjectOpenList = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(project)/github/\(kind.rawValue)",
                queryItems: [URLQueryItem(name: "limit", value: String(ProjectOpenList.requestLimit))],
                bearerToken: context.token
            )
            return try list.count(kind, repositoryKnown: repositoryKnown)
        }
    }
}
