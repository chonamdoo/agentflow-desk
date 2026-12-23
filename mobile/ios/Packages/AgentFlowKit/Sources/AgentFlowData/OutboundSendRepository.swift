import AgentFlowDomain
import Factory
import Foundation

public final class LiveOutboundSendRepository: OutboundSendRepository, Sendable {
    static let answerTimeout: TimeInterval = 300
    private static let maxCalls = 2

    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore

    public init(apiClient: AgentFlowAPIClient, profileStore: RemoteProfileStore) {
        self.apiClient = apiClient
        self.profileStore = profileStore
    }

    public func send(_ approval: ApprovalRequest, host: RemoteHostProfile) async throws -> OutboundSendResult {
        let context: HostRequestContext
        do {
            context = try await profileStore.boundRequestContext(for: host, requireWrite: true, requireToken: false)
        } catch DomainError.noActiveProfile {
            return .refused(reason: "연결한 컴퓨터가 바뀌어 보내지 않았어요.")
        } catch DomainError.serverRefused(let code, let message) {
            return .refused(reason: OutboundSendWire.refusalReason(code: code, message: message))
        } catch let error as DomainError {
            return .refused(reason: error.localizedDescription)
        }
        guard let preview = approval.sendPreview, let previewWire = preview.wireJson,
              let connector = RemoteHostProfile.encodePathSegment(preview.connectorId) else {
            return .refused(reason: "보낼 내용을 다 받지 못해 보내지 않았어요. 새로 고친 뒤 다시 시도해 주세요.")
        }
        let body = try OutboundSendWire.requestBody(approval, previewWire: previewWire)
        var lostAnswer = false
        for _ in 0..<Self.maxCalls {
            do {
                let answer = try await apiClient.postData(
                    baseURL: context.profile.baseURL,
                    path: "/api/connectors/\(connector)/send-execute",
                    data: body,
                    bearerToken: context.token,
                    answerTimeout: Self.answerTimeout,
                    acceptedErrorStatuses: Set(400...599)
                )
                let result = OutboundSendWire.read(statusCode: answer.statusCode, body: answer.data)
                if lostAnswer, case .refused = result { return .unanswered }
                return result
            } catch DomainError.unauthorized {
                throw DomainError.unauthorized
            } catch DomainError.serverRefused(let code, let message) {
                return lostAnswer ? .unanswered : .refused(reason: OutboundSendWire.refusalReason(code: code, message: message))
            } catch DomainError.transportFailure(let kind, _) where kind != .timedOut {
                lostAnswer = true
                guard await profileStore.isContextActive(context) else { return .unanswered }
            } catch {
                return .unanswered
            }
        }
        return .unanswered
    }
}

public extension Container {
    var outboundSendRepository: Factory<any OutboundSendRepository> {
        self {
            LiveOutboundSendRepository(apiClient: self.apiClient(), profileStore: self.remoteProfileStore())
        }.singleton
    }
}
