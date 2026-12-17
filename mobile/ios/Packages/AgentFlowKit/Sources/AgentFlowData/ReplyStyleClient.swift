import AgentFlowDomain
import Foundation

struct ReplyStyleContext: Decodable, Sendable, Equatable {
    let accountId: String
    let deviceId: String

    var valid: Bool {
        [accountId, deviceId].allSatisfy { value in
            (1...128).contains(value.utf8.count)
                && value.utf8.allSatisfy { byte in
                    (48...57).contains(byte) || (65...90).contains(byte) || (97...122).contains(byte)
                        || [45, 46, 58, 95].contains(byte)
                }
        }
    }
}

private struct ReplyStyleSnapshot: Decodable {
    let capabilities: SnapshotResponseDTO.CapabilitiesEnvelopeDTO?

    var available: Bool {
        capabilities?.schema == 1 && capabilities?.items?["personal_assist.reply_style"]?.state == "available"
    }
}

struct ReplyStyleResponse: Decodable, Sendable {
    struct Example: Decodable, Sendable {
        let accountId: String
    }

    let accountId: String
    let styleActive: Bool
    let examples: [Example]

    func matches(_ context: ReplyStyleContext) -> Bool {
        context.valid && accountId == context.accountId && styleActive == !examples.isEmpty
            && examples.count <= 10 && examples.allSatisfy { $0.accountId == accountId }
    }
}

package struct ReplyStyleSettings: Sendable {
    fileprivate let identity: ReplyStyleContext
    package let count: Int

    package func canSave(_ draft: String) -> Bool {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        return count < 10 && (1...1000).contains(text.unicodeScalars.count)
            && draft.unicodeScalars.allSatisfy { scalar in
                let code = scalar.value
                return [9, 10, 13].contains(code) || (code >= 32 && !(127...159).contains(code))
            }
    }
}

package enum ReplyStyleAction: Sendable {
    case load
    case save(ReplyStyleSettings, String)
    case revoke(ReplyStyleSettings)
}

extension WorkspaceClient {
    package func replyStyle(_ action: ReplyStyleAction) async throws -> ReplyStyleSettings {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: true)
        return try await profiles.executeIsolated(context: context) { session in
            let url = session.profile.baseURL
            let snapshot: ReplyStyleSnapshot = try await api.get(baseURL: url, path: "/api/snapshot", bearerToken: session.token)
            guard snapshot.available else { throw DomainError.noActiveProfile }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let identity: ReplyStyleContext = try await api.get(
                baseURL: url, path: "/api/personal-assist/context", bearerToken: session.token
            )
            guard identity.valid else { throw DomainError.noActiveProfile }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let path = "/api/personal-assist/style"
            switch action {
            case .load:
                break
            case let .save(settings, text):
                guard settings.identity == identity else { throw DomainError.noActiveProfile }
                guard settings.canSave(text) else { throw DomainError.invalidInput("예문을 확인하세요.") }
                struct Saved: Decodable { let example: ReplyStyleResponse.Example }
                let saved: Saved = try await api.post(
                    baseURL: url, path: path + "/examples",
                    body: ["accountId": identity.accountId, "text": text.trimmingCharacters(in: .whitespacesAndNewlines)], bearerToken: session.token
                )
                guard saved.example.accountId == identity.accountId else { throw DomainError.noActiveProfile }
            case let .revoke(settings):
                guard settings.identity == identity else { throw DomainError.noActiveProfile }
                struct Revoked: Decodable { let revoked: Bool }
                let result: Revoked = try await api.post(
                    baseURL: url, path: path + "/revoke", body: ["accountId": identity.accountId], bearerToken: session.token
                )
                guard result.revoked else { throw DomainError.noActiveProfile }
            }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let result: ReplyStyleResponse = try await api.get(
                baseURL: url, path: path,
                queryItems: [URLQueryItem(name: "accountId", value: identity.accountId)], bearerToken: session.token
            )
            guard result.matches(identity) else { throw DomainError.noActiveProfile }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let latest: ReplyStyleContext = try await api.get(
                baseURL: url, path: "/api/personal-assist/context", bearerToken: session.token
            )
            guard latest == identity else { throw DomainError.noActiveProfile }
            return ReplyStyleSettings(identity: identity, count: result.examples.count)
        }
    }
}
