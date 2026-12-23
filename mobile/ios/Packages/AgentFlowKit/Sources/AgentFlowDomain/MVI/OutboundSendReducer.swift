import Foundation

enum OutboundSendReducer {
    static let alreadyApprovedCode = "approval_not_pending"

    static func decide(
        _ state: InboxState, approval: ApprovalRequest, decision: ApprovalResolution
    ) -> ReduceResult<InboxState, InboxEffect>? {
        guard approval.sendPreview != nil else { return nil }
        let card = state.outboundSends[approval.id]
        guard approval.awaitingSend || card != nil else { return nil }
        guard decision == .approve, card.map(\.isRefused) ?? true else { return ReduceResult(state: state) }
        return start(state, approval: approval)
    }

    static func approving(_ state: inout InboxState, approval: ApprovalRequest, decision: ApprovalResolution) {
        guard approval.sendPreview != nil, decision == .approve else { return }
        state.outboundSends[approval.id] = OutboundSendCard(approval: approval, phase: .approving)
    }

    static func decided(_ state: inout InboxState, outcome: ApprovalOutcome) -> ReduceResult<InboxState, InboxEffect>? {
        guard let card = state.outboundSends[outcome.approvalId], card.phase == .approving else { return nil }
        let approved = outcome.refusalCode.map { $0 == alreadyApprovedCode } ?? outcome.acceptedByServer
        guard approved else {
            state.outboundSends[outcome.approvalId] = nil
            return nil
        }
        return start(state, approval: card.approval)
    }

    static func undecided(_ state: inout InboxState, approvalId: String, message: String) -> String {
        guard state.outboundSends[approvalId]?.phase == .approving else { return message }
        state.outboundSends[approvalId] = nil
        return "\(message)\n메시지는 보내지 않았어요."
    }

    static func settled(
        _ state: InboxState, approvalId: String, result: OutboundSendResult, connection: Int, attempt: Int
    ) -> InboxState? {
        guard connection == state.connectionGeneration,
              let card = state.outboundSends[approvalId],
              card.phase == .sending, card.attempt == attempt else { return nil }
        var next = state
        next.outboundSends[approvalId] = OutboundSendCard(
            approval: card.approval, phase: .settled(result), attempt: attempt
        )
        next.settledSendCount += 1
        return next
    }

    static func checkAgain(_ state: InboxState, approvalId: String) -> ReduceResult<InboxState, InboxEffect> {
        guard let card = state.outboundSends[approvalId], card.result == .unanswered else {
            return ReduceResult(state: state)
        }
        return start(state, approval: card.approval)
    }

    static func loaded(_ state: inout InboxState) {
        let liveKeys = Dictionary(
            state.approvals.map { ($0.id, ApprovalDraftKey(approval: $0)) }, uniquingKeysWith: { first, _ in first }
        )
        let finished = state.outboundSends
            .filter { liveKeys[$0.key] == nil && $0.value.result != nil }
            .sorted { $0.value.attempt > $1.value.attempt }
            .dropFirst(InboxState.resolvedMessageLimit)
            .map { $0.key }
        let replaced = state.outboundSends
            .filter { id, card in liveKeys[id].map { $0 != ApprovalDraftKey(approval: card.approval) } ?? false }
            .map { $0.key }
        for id in finished + replaced { state.outboundSends[id] = nil }
    }

    private static func start(_ state: InboxState, approval: ApprovalRequest) -> ReduceResult<InboxState, InboxEffect> {
        var next = state
        next.outboundSendAttempt += 1
        next.decisionErrors[approval.id] = nil
        next.refusals[approval.id] = nil
        next.outboundSends[approval.id] = OutboundSendCard(
            approval: approval, phase: .sending, attempt: next.outboundSendAttempt
        )
        return ReduceResult(state: next, effects: [.executeSend(
            approval: approval, connection: next.connectionGeneration, attempt: next.outboundSendAttempt
        )])
    }
}
