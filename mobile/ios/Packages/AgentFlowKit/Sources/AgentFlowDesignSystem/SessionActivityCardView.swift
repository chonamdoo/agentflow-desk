import AgentFlowDomain
import SwiftUI

public struct SessionActivityCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let card: SessionActivityCard
    @State private var expanded = false

    public init(card: SessionActivityCard) {
        self.card = card
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Button {
                if card.detail != nil {
                    expanded.toggle()
                }
            } label: {
                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                    Image(systemName: card.kind.systemImage)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg2)
                        .frame(width: AgentFlowComponentSize.iconMd, height: AgentFlowComponentSize.iconMd)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            Text(card.kind.labelKo)
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                            if let statusLabel = card.statusLabelKo {
                                Text(statusLabel)
                                    .font(AgentFlowFont.xxxs.weight(.semibold))
                                    .foregroundStyle(statusForeground(palette))
                                    .padding(.horizontal, AgentFlowSpace.u1_5)
                                    .padding(.vertical, AgentFlowSpace.u0_5)
                                    .background(Capsule().fill(palette.hov))
                            }
                            if card.hasRedaction {
                                Text("민감 정보 가림")
                                    .font(AgentFlowFont.xxxs.weight(.semibold))
                                    .foregroundStyle(palette.fg2)
                                    .padding(.horizontal, AgentFlowSpace.u1_5)
                                    .padding(.vertical, AgentFlowSpace.u0_5)
                                    .background(Capsule().fill(palette.s2))
                                    .accessibilityIdentifier("activity-card-redacted-badge-\(card.id)")
                            }
                            Spacer(minLength: 0)
                            if card.detail != nil {
                                Image(systemName: expanded ? "chevron.up" : "chevron.down")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                            }
                        }
                        Text(verbatim: card.title)
                            .font(AgentFlowFont.ui.monospaced())
                            .foregroundStyle(palette.fg)
                            .lineLimit(2)
                            .truncationMode(.middle)
                            .multilineTextAlignment(.leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("session-activity-card-\(card.id)")

            if card.hasRedaction {
                Text(SecretRedactionMask.noticeKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("activity-card-redacted-notice-\(card.id)")
            }

            if expanded, let detail = card.detail, !detail.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    Text(verbatim: detail)
                        .font(AgentFlowFont.xxs.monospaced())
                        .foregroundStyle(palette.fg2)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(AgentFlowSpace.u2)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .fill(palette.s2)
                )
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.s1)
        )
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
        )
    }

    private func statusForeground(_ palette: AgentFlowPalette) -> Color {
        if let exitCode = card.exitCode, exitCode != 0 {
            return palette.failed
        }
        let lower = card.status?.lowercased() ?? ""
        if lower == "failed" || lower == "error" {
            return palette.failed
        }
        return palette.fg2
    }
}
