import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct SessionQueueSheet: View {
    static let stopWarning = "지금 보내면 하던 답을 멈춰요"
    static let idleHint = "하나씩 보내거나 지울 수 있어요"

    @Environment(\.colorScheme) private var colorScheme
    let messages: [QueuedSessionMessage]
    var blocks: [String: QueuedMessageBlock] = [:]
    var isSessionActive: Bool = true
    let showsActions: Bool
    let canAct: Bool
    let onSendNow: (String) -> Void
    let onCancel: (String) -> Void
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(title: "기다리는 말 \(messages.count)", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if showsActions {
                    Text(isSessionActive ? Self.stopWarning : Self.idleHint)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .accessibilityIdentifier("session-queue-sheet-warning")
                }
                ForEach(messages) { message in
                    row(message, palette: palette)
                }
            }
            .padding(.top, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .presentationDetents([.medium, .large])
    }

    private func row(_ message: QueuedSessionMessage, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(verbatim: Self.title(message))
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg)
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("session-queue-sheet-text-\(message.id)")
            if let status = blocks[message.id]?.statusKo {
                Text(status)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("session-queue-sheet-blocked-\(message.id)")
            }
            if showsActions, blocks[message.id] != .parked {
                HStack(spacing: AgentFlowSpace.u2) {
                    if blocks[message.id] != .behindParked {
                        Button("지금 보내기") { onSendNow(message.id) }
                            .accessibilityIdentifier("session-queue-sheet-send-now-\(message.id)")
                    }
                    Button("취소") { onCancel(message.id) }
                        .accessibilityIdentifier("session-queue-sheet-cancel-\(message.id)")
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(!canAct)
            }
        }
        .padding(AgentFlowSpace.u3)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                .fill(palette.hov)
        )
    }

    private static func title(_ message: QueuedSessionMessage) -> String {
        guard message.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return message.text }
        return message.attachmentCount > 0 ? "첨부파일 \(message.attachmentCount)개" : "대기 중인 말"
    }
}
