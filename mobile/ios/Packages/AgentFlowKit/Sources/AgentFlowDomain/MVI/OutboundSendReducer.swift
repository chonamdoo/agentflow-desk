import Foundation

enum OutboundSendReducer {
    static let notPendingCode = "approval_not_pending"
    private static let unconfirmedMessage = "연결이 끊겨 승인됐는지 확인하지 못했어요. 메시지는 보내지 않았어요."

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
        let accepted = outcome.refusalCode == nil && outcome.acceptedByServer
        guard let card = state.outboundSends[outcome.approvalId], card.phase == .approving else {
            if accepted { forget(&state.outboundSends, replacedBy: outcome.approvalId) }
            return nil
        }
        if let code = outcome.refusalCode, code == notPendingCode {
            state.outboundSends[outcome.approvalId] = OutboundSendCard(
                approval: card.approval, phase: .confirming(ApprovalRefusal(code: code, message: outcome.message))
            )
            let fetch = state.fetchApprovals()
            return ReduceResult(state: state, effects: [fetch])
        }
        guard accepted else {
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
        var shown = result
        if card.isCheck, case .refused = result { shown = .unanswered }
        if case .sent = shown { forget(&next.outboundSends, replacedBy: approvalId) }
        next.outboundSends[approvalId] = OutboundSendCard(
            approval: card.approval, phase: .settled(shown), attempt: attempt
        )
        next.settledSendCount += 1
        return next
    }

    static func checkAgain(_ state: InboxState, approvalId: String) -> ReduceResult<InboxState, InboxEffect> {
        guard let card = state.outboundSends[approvalId], card.result == .unanswered else {
            return ReduceResult(state: state)
        }
        return start(state, approval: card.approval, isCheck: true)
    }

    static func loadFailed(_ state: inout InboxState) {
        for (id, card) in state.outboundSends {
            guard case .confirming = card.phase else { continue }
            state.outboundSends[id] = nil
            state.decisionErrors[id] = unconfirmedMessage
        }
    }

    static func loaded(_ state: inout InboxState) -> [InboxEffect] {
        let effects = confirm(&state)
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
        return effects
    }

    private static func confirm(_ state: inout InboxState) -> [InboxEffect] {
        var effects: [InboxEffect] = []
        for (id, card) in state.outboundSends.sorted(by: { $0.key < $1.key }) {
            guard case .confirming(let refusal) = card.phase else { continue }
            let key = ApprovalDraftKey(approval: card.approval)
            if state.approvals.contains(where: { $0.awaitingSend && ApprovalDraftKey(approval: $0) == key }) {
                let started = start(state, approval: card.approval)
                state = started.state
                effects += started.effects
            } else {
                state.outboundSends[id] = nil
                state.setRefusal(refusal, for: id)
                state.decisionErrors[id] = "다른 기기에서 이미 처리됐을 수 있어요. 목록을 새로 고쳐 상태를 확인해 주세요."
                state.refusalBanner = "[\(refusal.code)] \(refusal.message)"
            }
        }
        return effects
    }

    private static func forget(_ cards: inout [String: OutboundSendCard], replacedBy approvalId: String) {
        for id in cards.filter({ $0.value.retryApprovalId == approvalId }).map(\.key) {
            cards[id] = nil
            forget(&cards, replacedBy: id)
        }
    }

    private static func start(
        _ state: InboxState, approval: ApprovalRequest, isCheck: Bool = false
    ) -> ReduceResult<InboxState, InboxEffect> {
        var next = state
        next.outboundSendAttempt += 1
        next.decisionErrors[approval.id] = nil
        next.setRefusal(nil, for: approval.id)
        next.outboundSends[approval.id] = OutboundSendCard(
            approval: approval, phase: .sending, attempt: next.outboundSendAttempt, isCheck: isCheck
        )
        return ReduceResult(state: next, effects: [.executeSend(
            approval: approval, connection: next.connectionGeneration, attempt: next.outboundSendAttempt
        )])
    }
}
