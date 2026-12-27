import AgentFlowAGUI
import AgentFlowDomain
import Foundation

enum SecretRequestUpdateDTO {
    static func update(from payload: [String: JsonValue]?) -> SecretRequestUpdate? {
        guard let payload,
              let sessionId = payload["sessionId"]?.stringValue, !sessionId.isEmpty,
              let requestId = payload["requestId"]?.stringValue, !requestId.isEmpty,
              let status = payload["status"]?.stringValue.flatMap(SecretRequestStatus.init(rawValue:)) else { return nil }
        return SecretRequestUpdate(sessionId: sessionId, requestId: requestId, status: status)
    }
}

private struct SecretRequestFieldDTO: Decodable, Sendable {
    let name: String
    let label: String
    let placeholder: String?
    let secret: Bool
    let optional: Bool
}

private struct SecretRequestDTO: Decodable, Sendable {
    let requestId: String
    let sessionId: String
    let turnId: String
    let label: String
    let reason: String
    let url: String?
    let fields: [SecretRequestFieldDTO]
    let status: String
    let templateId: String
    let createdAt: FlexibleTimestamp

    func toDomain(sessionId expected: String) -> SecretRequest? {
        guard templateId == SecretRequestContract.templateId,
              sessionId == expected,
              SecretRequestContract.fieldCount.contains(fields.count),
              Set(fields.map(\.name)).count == fields.count,
              let status = SecretRequestStatus(rawValue: status) else { return nil }
        return SecretRequest(
            id: requestId,
            sessionId: sessionId,
            turnId: turnId,
            label: label,
            reason: reason,
            url: url.flatMap(URL.init(string:)).flatMap { $0.scheme?.lowercased() == "https" && $0.host() != nil ? $0 : nil },
            fields: fields.map {
                SecretRequestField(
                    name: $0.name, label: $0.label, placeholder: $0.placeholder,
                    isSecret: $0.secret, isOptional: $0.optional
                )
            },
            status: status,
            createdAt: createdAt.date
        )
    }
}

private struct SecretRequestListDTO: Decodable, Sendable {
    let sessionId: String
    let secretRequests: [SecretRequestDTO]
}

private struct SecretRequestAnswerBody: Encodable, Sendable {
    struct Answer: Encodable, Sendable {
        let type: String
        let values: [String: String]?
    }

    let answer: Answer

    init(_ answer: SecretRequestAnswer) {
        self.answer = switch answer {
        case .save(let values): Answer(type: "save", values: values.plaintext)
        case .decline: Answer(type: "decline", values: nil)
        }
    }
}

private struct SecretRequestReceiptDTO: Decodable, Sendable {
    let status: String
    let answeredAt: String
}

public final class LiveSecretRequestClient: SecretRequestRepository, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let boundHost: RemoteHostProfile

    public init(api: AgentFlowAPIClient, profileStore: RemoteProfileStore, boundHost: RemoteHostProfile) {
        self.api = api
        self.profileStore = profileStore
        self.boundHost = boundHost
    }

    private static func path(_ segments: String...) throws -> String {
        let encoded = segments.compactMap(RemoteHostProfile.encodePathSegment)
        guard encoded.count == segments.count else { throw DomainError.invalidInput("대상을 확인하세요.") }
        return "/api/sessions/" + encoded.joined(separator: "/")
    }

    public func fetchSecretRequests(sessionId: String) async throws -> [SecretRequest] {
        let path = try Self.path(sessionId, "secret-requests")
        let context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: false)
        return try await profileStore.executeIsolated(context: context) { bound in
            let list: SecretRequestListDTO = try await api.get(
                baseURL: bound.profile.baseURL,
                path: path,
                bearerToken: bound.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            guard list.sessionId == sessionId else { throw DomainError.networkFailure("secret request session mismatch") }
            return list.secretRequests.compactMap { $0.toDomain(sessionId: sessionId) }
        }
    }

    public func answerSecretRequest(
        sessionId: String,
        requestId: String,
        answer: SecretRequestAnswer
    ) async throws -> SecretRequestStatus {
        let path = try Self.path(sessionId, "secret-requests", requestId, "answer")
        let context = try await profileStore.boundRequestContext(for: boundHost, requireWrite: true)
        return try await profileStore.executeIsolated(context: context) { bound in
            let receipt: SecretRequestReceiptDTO = try await api.post(
                baseURL: bound.profile.baseURL,
                path: path,
                body: SecretRequestAnswerBody(answer),
                bearerToken: bound.token
            )
            guard let status = SecretRequestStatus(rawValue: receipt.status), status == .saved || status == .declined else {
                throw DomainError.networkFailure("secret request receipt mismatch")
            }
            return status
        }
    }
}
