import AgentFlowDomain
import Foundation

private struct QueuedSendReceiptDTO: Decodable, Sendable {
    let ok: Bool?
}

extension WorkspaceClient {
    package func sendQueuedMessage(sessionId: String, queueId: String) async throws {
        let (context, path) = try await queuedMessage(sessionId: sessionId, queueId: queueId)
        try await profiles.executeIsolated(context: context) { context in
            let _: QueuedSendReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL, path: path + "/send-now",
                body: EmptyBody(), bearerToken: context.token
            )
        }
    }

    package func deleteQueuedMessage(sessionId: String, queueId: String) async throws {
        let (context, path) = try await queuedMessage(sessionId: sessionId, queueId: queueId)
        try await profiles.executeIsolated(context: context) { context in
            try await api.delete(baseURL: context.profile.baseURL, path: path, bearerToken: context.token)
        }
    }

    private func queuedMessage(sessionId: String, queueId: String) async throws -> (HostRequestContext, String) {
        guard let session = RemoteHostProfile.encodePathSegment(sessionId),
              let message = RemoteHostProfile.encodePathSegment(queueId) else {
            throw DomainError.invalidInput("대상을 확인하세요.")
        }
        let context = try await profiles.boundRequestContext(for: host, requireWrite: true)
        return (context, "/api/sessions/\(session)/queue/\(message)")
    }
}
