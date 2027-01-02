import AgentFlowDomain
import Foundation

enum OutboundSendMapper {
    static func approvals(_ dto: ApprovalsListResponseDTO, body: Data) -> [ApprovalRequest] {
        let previews = OutboundSendPreviewWire.previews(in: body)
        let cards: [String: ApprovalsListResponseDTO.NeedsYouCardDTO] = (dto.cards ?? []).reduce(into: [:]) { acc, card in
            acc[card.approvalId] = card
        }
        let stopped = DtoMapper.mapStoppedRuns(dto.cards)
        let stoppedIds = Set(stopped.map(\.id))
        let stoppedRuns = Set(stopped.map(\.runId))
        let listed = Set(dto.approvals.map(\.approvalId))
        let pending = dto.approvals
            .filter { item in
                !stoppedIds.contains(item.approvalId)
                    && !(item.actionClass == "resume_run" && stoppedRuns.contains(item.runId))
            }
            .map { item in
                DtoMapper.mapApproval(item, card: cards[item.approvalId], previewWire: previews[item.approvalId])
            }
        let unsent = (dto.cards ?? [])
            .filter { !listed.contains($0.approvalId) && !stoppedIds.contains($0.approvalId) }
            .compactMap { unsentApproval($0, previewWire: previews[$0.approvalId]) }
        return pending + unsent + stopped
    }

    private static func unsentApproval(
        _ card: ApprovalsListResponseDTO.NeedsYouCardDTO, previewWire: String?
    ) -> ApprovalRequest? {
        guard card.status == "approved", card.sendPreview != nil,
              let botId = card.botId, let runId = card.runId, let actionClass = card.actionClass,
              let payloadSha256 = card.payloadSha256, let policyEpoch = card.policyEpoch else { return nil }
        let item = ApprovalsListResponseDTO.ApprovalItemDTO(
            approvalId: card.approvalId,
            cardId: card.cardId,
            botId: botId,
            botName: card.botName,
            runId: runId,
            actionId: card.actionId,
            actionClass: actionClass,
            title: nil,
            tool: nil,
            target: nil,
            payloadSha256: payloadSha256,
            explanation: nil,
            reversible: card.reversible,
            tainted: card.tainted,
            policyEpoch: policyEpoch,
            createdAt: card.createdAt,
            expiresAt: card.expiresAt,
            summary: card.summary,
            sendPreview: card.sendPreview,
            skillScript: card.skillScript,
            securityWarning: card.securityWarning,
            turnHasNonEmptyPlan: card.turnHasNonEmptyPlan
        )
        return DtoMapper.mapApproval(item, card: card, previewWire: previewWire, awaitingSend: true)
    }
}
