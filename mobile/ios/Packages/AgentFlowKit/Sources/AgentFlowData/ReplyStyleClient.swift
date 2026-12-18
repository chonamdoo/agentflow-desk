import AgentFlowDomain
import Foundation

package struct ReplyStyleContext: Decodable, Sendable, Equatable {
    let accountId: String
    let deviceId: String

    var valid: Bool {
        [accountId, deviceId].allSatisfy(Self.validId)
    }

    static func validId(_ value: String) -> Bool {
        (1...128).contains(value.utf8.count)
            && value.utf8.allSatisfy { byte in
                (48...57).contains(byte) || (65...90).contains(byte) || (97...122).contains(byte)
                    || [45, 46, 58, 95].contains(byte)
            }
    }

    static func validPathId(_ value: String) -> Bool {
        validId(value) && value != "." && value != ".."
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
        let exampleId: String?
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
    package let identity: ReplyStyleContext
    package let count: Int

    package func canSave(_ draft: String) -> Bool {
        count < 10 && canRequestDraft(draft)
    }

    package func canRequestDraft(_ draft: String) -> Bool {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        return (1...1000).contains(text.unicodeScalars.count)
            && draft.unicodeScalars.allSatisfy { scalar in
                let code = scalar.value
                return [9, 10, 13].contains(code) || (code >= 32 && !(127...159).contains(code))
            }
    }
}

package enum ReplyStyleFailure: Error, Equatable {
    case denied
    case rejected
    case retry

    init(status: Int, saving: Bool) {
        switch status {
        case 401, 403: self = .denied
        case 400, 422: self = saving ? .rejected : .retry
        default: self = .retry
        }
    }
}

package enum ReplyStyleAction: Sendable {
    case load
    case save(ReplyStyleSettings, String, PersonalSendPermit)
    case revoke(ReplyStyleSettings, PersonalSendPermit)
}

extension WorkspaceClient {
    package func replyStyle(_ action: ReplyStyleAction) async throws -> ReplyStyleSettings {
        do {
            return try await verifiedReplyStyle(action)
        } catch let failure as ReplyStyleFailure {
            throw failure
        } catch let cancellation as CancellationError {
            throw cancellation
        } catch DomainError.noActiveProfile, DomainError.unauthorized, DomainError.serverRefused {
            throw ReplyStyleFailure.denied
        } catch {
            throw ReplyStyleFailure.retry
        }
    }

    private func verifiedReplyStyle(_ action: ReplyStyleAction) async throws -> ReplyStyleSettings {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: true)
        return try await profiles.executeIsolated(context: context) { session in
            let url = session.profile.baseURL
            let snapshot: ReplyStyleSnapshot = try await api.get(baseURL: url, path: "/api/snapshot", bearerToken: session.token, classifyReplyStyle: true)
            guard snapshot.available else {
                if case .load = action { throw ReplyStyleFailure.denied }
                throw ReplyStyleFailure.retry
            }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let identity: ReplyStyleContext = try await api.get(
                baseURL: url, path: "/api/personal-assist/context", bearerToken: session.token, classifyReplyStyle: true
            )
            guard identity.valid else { throw DomainError.noActiveProfile }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let path = "/api/personal-assist/style"
            switch action {
            case .load:
                break
            case let .save(settings, text, permit):
                guard settings.identity == identity else { throw DomainError.noActiveProfile }
                guard settings.canSave(text) else { throw ReplyStyleFailure.rejected }
                struct Saved: Decodable { let example: ReplyStyleResponse.Example }
                let saved: Saved
                try permit.claim()
                do {
                    saved = try await api.post(
                        baseURL: url, path: path + "/examples",
                        body: ["accountId": identity.accountId, "text": text.trimmingCharacters(in: .whitespacesAndNewlines)], bearerToken: session.token, classifyReplyStyle: true
                    )
                } catch ReplyStyleFailure.rejected {
                    try Task.checkCancellation()
                    try await profiles.verifyContextActive(session)
                    let current: ReplyStyleContext = try await api.get(
                        baseURL: url, path: "/api/personal-assist/context", bearerToken: session.token, classifyReplyStyle: true
                    )
                    guard current == identity else { throw ReplyStyleFailure.denied }
                    throw ReplyStyleFailure.rejected
                }
                guard saved.example.accountId == identity.accountId else { throw DomainError.noActiveProfile }
            case let .revoke(settings, permit):
                guard settings.identity == identity else { throw DomainError.noActiveProfile }
                struct Revoked: Decodable { let revoked: Bool }
                try permit.claim()
                let result: Revoked = try await api.post(
                    baseURL: url, path: path + "/revoke", body: ["accountId": identity.accountId], bearerToken: session.token, classifyReplyStyle: true
                )
                guard result.revoked else { throw ReplyStyleFailure.retry }
            }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let result: ReplyStyleResponse = try await api.get(
                baseURL: url, path: path,
                queryItems: [URLQueryItem(name: "accountId", value: identity.accountId)], bearerToken: session.token, classifyReplyStyle: true
            )
            guard result.matches(identity) else { throw DomainError.noActiveProfile }
            try Task.checkCancellation()
            try await profiles.verifyContextActive(session)
            let latest: ReplyStyleContext = try await api.get(
                baseURL: url, path: "/api/personal-assist/context", bearerToken: session.token, classifyReplyStyle: true
            )
            guard latest == identity else { throw DomainError.noActiveProfile }
            return ReplyStyleSettings(identity: identity, count: result.examples.count)
        }
    }
}
