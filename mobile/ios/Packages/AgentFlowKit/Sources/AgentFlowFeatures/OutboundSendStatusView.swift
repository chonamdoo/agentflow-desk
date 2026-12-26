import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct OutboundSendStatus: Equatable {
    struct Notice: Equatable {
        let title: String
        let detail: String
        let tone: StatusTone
        let icon: String
    }

    let approval: ApprovalRequest
    let card: OutboundSendCard?

    static func approval(_ id: String, in state: InboxState) -> ApprovalRequest? {
        state.approvals.first { $0.id == id } ?? state.outboundSends[id]?.approval
    }

    var isSending: Bool { card?.phase == .sending }

    var replacesDecision: Bool {
        if let card { return card.phase != .approving }
        return approval.awaitingSend
    }

    var isFinished: Bool {
        guard let result = card?.result else { return false }
        switch result {
        case .sent, .notSent, .unknown: return true
        case .unanswered, .refused: return false
        }
    }

    static func canCheck(scope: MobileScope?) -> Bool { scope == .standard }

    func showsSendGate(scope: MobileScope?, estopActive: Bool, hostMode: HostMode?) -> Bool {
        guard approval.sendPreview != nil, !(offersCheck && Self.canCheck(scope: scope)) else { return false }
        return !MobileBotActionGate.canApproveOutboundSend(scope: scope, estopActive: estopActive, hostMode: hostMode)
    }

    var offersSend: Bool { replacesDecision && (card?.isRefused ?? true) }
    var offersCheck: Bool { card?.result == .unanswered }
    var retryApprovalId: String? { card?.retryApprovalId }

    var notice: Notice {
        if case .confirming? = card?.phase {
            return Notice(
                title: "승인됐는지 확인하고 있어요",
                detail: "확인되면 바로 보내요. 아직 나가지 않았어요.",
                tone: .needs,
                icon: "hourglass"
            )
        }
        guard let result = card?.result else {
            return isSending
                ? Notice(title: "메시지를 보내고 있어요", detail: "메신저에 따라 1분 넘게 걸릴 수 있어요.", tone: .needs, icon: "paperplane")
                : Notice(
                    title: "아직 보내지 않았어요",
                    detail: "승인은 끝났지만 메시지는 나가지 않았어요. 보내기를 누르면 나가요.",
                    tone: .needs,
                    icon: "exclamationmark.triangle"
                )
        }
        switch result {
        case .sent:
            return Notice(title: "보냈어요", detail: approval.sendPreview?.formattedRecipientsTarget ?? "", tone: .done, icon: "checkmark")
        case .notSent(let reason, let retryApprovalId):
            return Notice(
                title: "메시지를 보내지 못했어요",
                detail: retryApprovalId == nil ? reason : "\(reason)\n다시 보내려면 새 카드에서 한 번 더 승인해 주세요.",
                tone: .failed,
                icon: "exclamationmark.triangle"
            )
        case .unknown(let reason):
            return Notice(
                title: "보냈는지 확인하지 못했어요",
                detail: [reason, "이미 나갔을 수 있어요. 메신저에서 확인해 주세요."].compactMap { $0 }.joined(separator: "\n"),
                tone: .needs,
                icon: "questionmark.circle"
            )
        case .unanswered:
            return Notice(
                title: "보냈는지 확인하지 못했어요",
                detail: "서버의 답을 받지 못했어요. 결과 확인을 누르면 결과를 받아 와요. 아직 나가지 않았다면 이때 한 번만 나가요.",
                tone: .needs,
                icon: "questionmark.circle"
            )
        case .refused(let reason):
            return Notice(title: "승인했지만 보내지 않았어요", detail: reason, tone: .failed, icon: "exclamationmark.triangle")
        }
    }
}

struct OutboundSendStatusView: View {
    let status: OutboundSendStatus
    let canAct: Bool
    let canCheck: Bool
    let onSend: () -> Void
    let onCheck: () -> Void
    let onOpenApproval: (String) -> Void

    var body: some View {
        let notice = status.notice
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            InlineNotice(tone: notice.tone, icon: notice.icon, title: notice.title, detail: notice.detail)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("outbound-send-status")
            if status.isSending {
                ResultButton(title: "보내기", phase: .working("보내는 중")) {}
                    .accessibilityIdentifier("outbound-send-working")
            }
            if status.offersSend {
                ResultButton(title: "보내기", systemImage: "paperplane", phase: .idle, action: onSend)
                    .disabled(!canAct)
                    .accessibilityIdentifier("outbound-send-start")
            }
            if status.offersCheck {
                ResultButton(title: "결과 확인", systemImage: "arrow.clockwise", phase: .idle, action: onCheck)
                    .disabled(!canCheck)
                    .accessibilityIdentifier("outbound-send-check")
            }
            if let retryApprovalId = status.retryApprovalId {
                Button("다시 보내기") { onOpenApproval(retryApprovalId) }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("outbound-send-retry")
            }
        }
        .onChange(of: notice.title) { _, title in
            AccessibilityNotification.Announcement(title).post()
        }
    }
}
