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

extension ApprovalRequest {
    var isStoppedRunWithoutRecord: Bool {
        source == .stoppedRun && id.hasPrefix("needs_you:")
    }
}

extension ApprovalsListResponseDTO.NeedsYouCardDTO {
    var isStoppedRun: Bool {
        source == "needs_you_run" && descriptor?.actionClass == "resume_run"
    }
}

extension DtoMapper {
    static func approvalsWithStoppedRuns(
        _ dto: ApprovalsListResponseDTO,
        cards: [String: ApprovalsListResponseDTO.NeedsYouCardDTO]
    ) -> [ApprovalRequest] {
        let stopped = mapStoppedRuns(dto.cards)
        let ids = Set(stopped.map(\.id))
        let runs = Set(stopped.map(\.runId))
        let others = dto.approvals.filter { item in
            !ids.contains(item.approvalId) && !(item.actionClass == "resume_run" && runs.contains(item.runId))
        }
        return others.map { mapApproval($0, card: cards[$0.approvalId]) } + stopped
    }

    static func mapStoppedRuns(_ cards: [ApprovalsListResponseDTO.NeedsYouCardDTO]?) -> [ApprovalRequest] {
        var listed = Set<String>()
        return (cards ?? []).compactMap { card in
            guard card.isStoppedRun,
                  let botId = card.botId,
                  let runId = card.runId,
                  listed.insert(runId).inserted else { return nil }
            let botName = card.botName ?? botId
            return ApprovalRequest(
                id: card.approvalId,
                cardId: card.cardId,
                source: .stoppedRun,
                botId: botId,
                botName: botName,
                runId: runId,
                actionId: card.approvalId,
                actionClass: .writeExternal,
                title: botName,
                authorityTool: card.descriptor?.tool ?? "",
                authorityTarget: runId,
                payloadSha256: "",
                botExplanation: card.botExplanation ?? "",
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
            let accepted = response.ok == true
            return ApprovalOutcome(
                approvalId: approval.id,
                decision: decision,
                acceptedByServer: accepted,
                refusalCode: accepted ? nil : "not_accepted",
                message: accepted ? "접수했습니다. 다음 상태에서 반영됩니다." : "요청한 일은 실행되지 않았습니다 (HTTP 200)"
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
