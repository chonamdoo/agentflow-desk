import AgentFlowDomain
import Foundation

enum OutboundSendEffect {
    static func run(
        _ approval: ApprovalRequest, host: RemoteHostProfile?, repository: any OutboundSendRepository
    ) async throws -> OutboundSendResult {
        guard let host else {
            return .refused(reason: DomainError.noActiveProfile.localizedDescription)
        }
        do {
            return try await repository.send(approval, host: host)
        } catch DomainError.unauthorized {
            throw DomainError.unauthorized
        } catch {
            return .unanswered
        }
    }
}
