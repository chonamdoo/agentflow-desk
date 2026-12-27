import AgentFlowDesignSystem
import SwiftUI

struct ConversationLoadingSkeleton: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.naraMotionPausedAt) private var pausedAt
    private static let groupCount = 3
    private static let widths: [CGFloat] = [0.25, 1, 0.72]
    private static let halfPulse: TimeInterval = 0.7

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u5) {
            ForEach(0..<Self.groupCount, id: \.self) { _ in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    ForEach(Self.widths, id: \.self) { fraction in
                        GeometryReader { proxy in
                            RoundedRectangle(cornerRadius: AgentFlowRadius.xs, style: .continuous)
                                .fill(palette.s2)
                                .frame(width: proxy.size.width * fraction)
                        }
                        .frame(height: AgentFlowSpace.u3)
                    }
                }
            }
        }
        .phaseAnimator(reduceMotion || pausedAt != nil ? [1] : [1, AgentFlowOpacity.muted]) { content, opacity in
            content.opacity(opacity)
        } animation: { _ in
            .easeInOut(duration: Self.halfPulse)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(NaraCopy.loadingConversation)
        .accessibilityIdentifier("conversation-loading")
    }
}

struct OlderMessagesButton: View {
    @Environment(\.colorScheme) private var colorScheme
    let isLoading: Bool
    let hasFailed: Bool
    let onLoad: () -> Void

    var title: String {
        if isLoading { return "이전 대화 불러오는 중…" }
        return hasFailed ? "불러오지 못했어요 · 다시 시도" : "이전 대화 더 보기"
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button(action: onLoad) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                if isLoading {
                    ProgressView()
                        .controlSize(.mini)
                        .tint(palette.fg3)
                }
                Text(title)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowLayout.controlMinHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .disabled(isLoading)
        .frame(maxWidth: .infinity)
    }
}

enum ConversationConnection: Equatable {
    case connected
    case connecting
    case reconnecting
    case disconnected(reason: String?)
}

struct ConversationConnectionLine: View {
    static let firstConnectionDelay: Duration = .seconds(1)

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraMotionPausedAt) private var pausedAt
    @State private var isTakingLong = false
    let connection: ConversationConnection

    private var words: String? {
        guard pausedAt == nil else { return nil }
        switch connection {
        case .connecting: return isTakingLong ? "연결 중…" : nil
        case .reconnecting: return "다시 연결하는 중…"
        case .connected, .disconnected: return nil
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u1_5) {
            if let words {
                ProgressView()
                    .controlSize(.mini)
                    .tint(palette.fg3)
                    .accessibilityHidden(true)
                Text(words)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                    .accessibilityIdentifier("conversation-connection-line")
            }
        }
        .task(id: connection) {
            isTakingLong = false
            guard connection == .connecting else { return }
            try? await Task.sleep(for: Self.firstConnectionDelay)
            guard !Task.isCancelled else { return }
            isTakingLong = true
        }
    }
}

struct ConversationDisconnectedNote: View {
    var reason: String?
    var actionIdentifier = "conversation-reconnect"
    let onReconnect: () -> Void

    var body: some View {
        NaraNote(
            message: NaraCopy.offline,
            reason: reason,
            tone: .offline,
            actionTitle: NaraCopy.reconnect,
            actionIdentifier: actionIdentifier,
            onAction: onReconnect
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("conversation-disconnected-note")
    }
}
