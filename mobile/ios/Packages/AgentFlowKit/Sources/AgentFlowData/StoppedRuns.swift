import AgentFlowDomain
import Foundation

private struct StoppedRunCancelDTO: Encodable, Sendable {
    let kind = "answer"
    let botId: String
    let runId: String
    let selectedOption = "cancel"
}

private struct StoppedRunCancelResponseDTO: Decodable, Sendable {
    let ok: Bool?
}

extension DtoMapper {
    static func mapStoppedRuns(_ cards: [ApprovalsListResponseDTO.NeedsYouCardDTO]?) -> [ApprovalRequest] {
        (cards ?? []).compactMap { card in
            guard card.source == "needs_you_run",
                  card.approvalId.hasPrefix("needs_you:"),
                  card.questionOptions?.isEmpty ?? true,
                  let botId = card.botId,
                  let runId = card.runId else { return nil }
            let botName = card.botName ?? botId
            return ApprovalRequest(
                id: card.approvalId,
                cardId: card.cardId,
                source: .stoppedRun,
                botId: botId,
                botName: botName,
                runId: runId,
                actionId: card.approvalId,
                actionClass: .writeLocal,
                title: botName,
                authorityTool: card.descriptor?.tool ?? "",
                authorityTarget: runId,
                payloadSha256: "",
                botExplanation: "",
                reversible: true,
                tainted: false,
                policyEpoch: card.policyEpoch ?? 1,
                createdAt: card.createdAt?.date ?? Date(),
                expiresAt: .distantFuture
            )
        }
    }
}

enum StoppedRunCancel {
    static func send(
        _ approval: ApprovalRequest,
        decision: ApprovalResolution,
        api: AgentFlowAPIClient,
        baseURL: URL,
        token: String?
    ) async throws -> ApprovalOutcome {
        guard decision == .deny else { throw DomainError.invalidInput("대상을 확인하세요.") }
        do {
            let response: StoppedRunCancelResponseDTO = try await api.post(
                baseURL: baseURL,
                path: "/api/bots/tickets/dispatch",
                body: StoppedRunCancelDTO(botId: approval.botId, runId: approval.runId),
                bearerToken: token
            )
            return ApprovalOutcome(
                approvalId: approval.id,
                decision: decision,
                acceptedByServer: response.ok == true,
                refusalCode: nil,
                message: "접수했습니다. 다음 상태에서 반영됩니다."
            )
        } catch DomainError.serverRefused(let code, let message) {
            return ApprovalOutcome(
                approvalId: approval.id,
                decision: decision,
                acceptedByServer: false,
                refusalCode: code,
                message: message
            )
        }
    }
}
