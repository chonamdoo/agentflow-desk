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
        return try await profiles.executeIsolated(context: context) { context in
            let receipt: ThinkStartReceipt = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions",
                body: ThinkStartRequest(input: ThinkStartRequest.Input(text: text)),
                bearerToken: context.token
            )
            guard ["started", "queued", "joined"].contains(receipt.status ?? ""),
                  let sessionId = receipt.sessionId, !sessionId.isEmpty else {
                throw DomainError.invalidInput("서버가 대화를 시작하지 않았어요.")
            }
            return sessionId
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
