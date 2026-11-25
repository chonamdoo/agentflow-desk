import AgentFlowDomain
import SwiftUI

public struct CardStateBadge: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: CardState

    public init(state: CardState) {
        self.state = state
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tint = palette.color(for: state.tone)
        HStack(spacing: 5) {
            Image(systemName: state.symbolName)
                .font(.system(size: 10.5, weight: .semibold))
                .foregroundStyle(tint)
            Text(state.label)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(
            Capsule(style: .continuous)
                .fill(tint.opacity(colorScheme == .dark ? 0.16 : 0.12))
        )
        .overlay(
            Capsule(style: .continuous)
                .strokeBorder(tint.opacity(0.35), lineWidth: 1)
        )
        .accessibilityElement(children: .combine)
        .accessibilityLabel("State \(state.label)")
    }
}

public struct ExitCodeBadge: View {
    @Environment(\.colorScheme) private var colorScheme
    private let exitCode: AfExitCode

    public init(exitCode: AfExitCode) {
        self.exitCode = exitCode
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tint = palette.color(for: exitCode.tone)
        HStack(spacing: 5) {
            Image(systemName: exitCode.isRefusal ? "hand.raised.fill" : (exitCode == .completed ? "checkmark.seal.fill" : "exclamationmark.triangle.fill"))
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(tint)
            Text("exit \(exitCode.rawValue) · \(exitCode.summary)")
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg2)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                .fill(tint.opacity(0.14))
        )
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                .strokeBorder(tint.opacity(0.32), lineWidth: 1)
        )
    }
}

public struct RefusalNoticeBanner: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let detail: String
    private let onDismiss: (() -> Void)?

    public init(title: String, detail: String, onDismiss: (() -> Void)? = nil) {
        self.title = title
        self.detail = detail
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
            Image(systemName: "hand.raised.circle.fill")
                .foregroundStyle(palette.refusal)
                .font(.system(size: 16))
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Text(detail)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
            }
            Spacer(minLength: 0)
            if let onDismiss {
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(AgentFlowSpace.u3)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.refusal.opacity(0.14))
        )
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .strokeBorder(palette.refusal.opacity(0.45), lineWidth: 1)
        )
    }
}
