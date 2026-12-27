import AgentFlowDomain
import Foundation

private struct WorktreeConflictSideDTO: Decodable, Sendable {
    let id: String
    let title: String?
}

private struct WorktreeConflictPairDTO: Decodable, Sendable {
    let sessionA: WorktreeConflictSideDTO
    let sessionB: WorktreeConflictSideDTO
    let sameWorktree: Bool?
    let overlappingPaths: [String]?
    let overlappingCount: Int?
}

private struct WorktreeConflictsDTO: Decodable, Sendable {
    let conflicts: [WorktreeConflictPairDTO]?
}

extension WorktreeConflictPair {
    package static func isLostAccess(_ error: Error) -> Bool {
        switch error {
        case DomainError.unauthorized: return true
        case DomainError.serverRefused(let code, _): return AgentFlowAPIClient.authLossForbiddenCodes.contains(code)
        default: return false
        }
    }
}

extension WorkspaceClient {
    package func worktreeConflicts(projectId: String) async throws -> [WorktreeConflictPair]? {
        guard let project = RemoteHostProfile.encodePathSegment(projectId) else {
            throw DomainError.invalidInput("대상을 확인하세요.")
        }
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        return try await profiles.executeIsolated(context: context) { bound in
            do {
                let report: WorktreeConflictsDTO = try await api.get(
                    baseURL: bound.profile.baseURL,
                    path: "/api/projects/\(project)/worktree-conflicts",
                    bearerToken: bound.token
                )
                return (report.conflicts ?? []).map { pair in
                    WorktreeConflictPair(
                        first: .init(id: pair.sessionA.id, title: pair.sessionA.title ?? ""),
                        second: .init(id: pair.sessionB.id, title: pair.sessionB.title ?? ""),
                        isSameWorktree: pair.sameWorktree == true,
                        paths: pair.overlappingPaths ?? [],
                        overlappingCount: pair.overlappingCount ?? 0
                    )
                }
            } catch DomainError.serverRefused(let code, _)
                where ["http_404", "not_found", "project_not_found"].contains(code) {
                return nil
            } catch DomainError.networkFailure("HTTP 404") {
                return nil
            }
        }
    }
}
