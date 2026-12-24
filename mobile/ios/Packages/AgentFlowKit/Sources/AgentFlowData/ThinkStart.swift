import AgentFlowDomain
import Foundation

private struct ThinkStartRequest: Encodable, Sendable {
    struct Input: Encodable, Sendable { let text: String }

    let role = "agent"
    let sessionMode = "ideation"
    let lens = "free_brainstorm"
    let input: Input
}

private struct ThinkStartReceipt: Decodable, Sendable {
    let status: String?
    let sessionId: String?
}

extension WorkspaceClient {
    package func startThinking(_ text: String) async throws -> String {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: true)
        do {
            let reply = try await api.postRawAllowingStatuses(
                baseURL: context.profile.baseURL,
                path: "/api/sessions",
                body: ThinkStartRequest(input: ThinkStartRequest.Input(text: text)),
                bearerToken: context.token,
                acceptedErrorStatuses: Set(500..<600)
            )
            guard reply.statusCode < 500 else { throw DomainError.networkFailure("HTTP \(reply.statusCode)") }
            let receipt = try api.decode(ThinkStartReceipt.self, from: reply.data)
            guard ["started", "queued", "joined"].contains(receipt.status ?? ""),
                  let sessionId = receipt.sessionId, !sessionId.isEmpty else {
                throw DomainError.invalidInput("서버가 대화를 시작하지 않았어요.")
            }
            return sessionId
        } catch {
            guard await profiles.isContextActive(context) else { throw DomainError.noActiveProfile }
            throw error
        }
    }
}

extension DtoMapper {
    static func mapThinkSessions(_ snapshot: SnapshotResponseDTO) -> [ProjectSessionSummary] {
        let modes: Set<String> = ["general", "ideation", "doc"]
        let blank: (String?) -> Bool = { ($0 ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        return (snapshot.sessions ?? [])
            .filter { modes.contains($0.sessionMode ?? "") && blank($0.projectId) && blank($0.archivedAt) }
            .reversed()
            .prefix(5)
            .map { mapProjectSession($0, projectName: "생각 정리") }
    }
}
