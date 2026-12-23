import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct QueuedMessageActions: View {
    static let readonlyReason = "보기 전용 연결이라 보내거나 지울 수 없어요."
    static let disconnectedReason = "컴퓨터와 연결이 끊겨 지금은 보내거나 지울 수 없어요."
    static let archivedReason = "보관한 대화예요. 보관을 해제하면 보내거나 지울 수 있어요."
    static let haltedReason = "전체 봇 멈춤이나 컴퓨터 상태 때문에 지금은 보낼 수 없어요."

    let message: ProjectSessionMessage
    let queueId: String
    let sessionId: String
    let connection: ConnectionStore?
    let sessionScope: MobileScope?
    let isArchived: Bool
    let canRun: Bool
    let onChanged: () -> Void

    @Environment(\.colorScheme) private var colorScheme
    @State private var isBusy = false
    @State private var refusal: String?

    static func reason(_ error: Error, delivery: MessageDelivery) -> String {
        guard let domain = error as? DomainError else { return error.localizedDescription }
        guard case .serverRefused(let code, _) = domain else { return domain.userFacingMessageKo }
        switch code {
        case "owner_required":
            return "이 컴퓨터의 서버는 아직 휴대폰에서 줄 선 말을 지우거나 보내는 것을 받지 않아요. 컴퓨터의 웹 화면에서 지울 수 있어요."
        case "unsupported":
            let next = delivery == .queued ? "답변이 끝나면 차례로 나가요." : "이 대화에 새 말을 보내면 이 말이 먼저 나가요."
            return "이 컴퓨터의 서버는 아직 줄 선 말을 골라 보내지 못해요. " + next
        case "already_sent":
            return "이미 보낸 말이에요."
        case "queue_item_not_found":
            return "이미 없어진 말이에요."
        case "session_archived":
            return archivedReason
        case "forbidden", "mobile_readonly":
            return readonlyReason
        default:
            return domain.userFacingMessageKo
        }
    }

    private var client: WorkspaceClient? {
        connection?.state.requiresRepair == true ? nil : connection?.state.workspace
    }

    private var blockedReason: String? {
        if sessionScope == .readonly { return Self.readonlyReason }
        if client == nil { return Self.disconnectedReason }
        if isArchived { return Self.archivedReason }
        return nil
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u2) {
                button("보내기", id: "send", disabled: blockedReason != nil || !canRun) { [sessionId, queueId] client in
                    try await client.sendQueuedMessage(sessionId: sessionId, queueId: queueId)
                }
                button("지우기", id: "delete", disabled: blockedReason != nil) { [sessionId, queueId] client in
                    try await client.deleteQueuedMessage(sessionId: sessionId, queueId: queueId)
                }
            }
            if let reason = blockedReason ?? refusal ?? (canRun ? nil : Self.haltedReason) {
                Text(reason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .multilineTextAlignment(.trailing)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("message-queue-reason-" + message.id)
            }
        }
    }

    private func button(
        _ title: String, id: String, disabled: Bool,
        action: @escaping @Sendable (WorkspaceClient) async throws -> Void
    ) -> some View {
        Button(title) { run(action) }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .fixedSize(horizontal: true, vertical: false)
            .disabled(disabled || isBusy)
            .accessibilityIdentifier("message-queue-\(id)-" + message.id)
    }

    private func run(_ action: @escaping @Sendable (WorkspaceClient) async throws -> Void) {
        guard !isBusy, let client else { return }
        isBusy = true
        refusal = nil
        let delivery = message.delivery
        Task {
            do {
                try await action(client)
                onChanged()
            } catch {
                refusal = Self.reason(error, delivery: delivery)
                if case DomainError.serverRefused(let code, _) = error,
                   code == "already_sent" || code == "queue_item_not_found" {
                    onChanged()
                }
            }
            isBusy = false
        }
    }
}
