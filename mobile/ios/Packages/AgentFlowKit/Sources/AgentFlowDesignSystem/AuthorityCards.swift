import AgentFlowDomain
import SwiftUI

public struct AuthoritySummaryCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let summary: AuthoritySummary

    public init(summary: AuthoritySummary) {
        self.summary = summary
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: 6) {
                Image(systemName: "checkmark.shield")
                    .foregroundStyle(palette.fg2)
                    .font(.system(size: 13, weight: .semibold))
                Text(summary.title.isEmpty ? "AgentFlow 검증 요약" : summary.title)
                    .font(AgentFlowFont.monoXxs)
                    .tracking(1.0)
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
            }

            VStack(spacing: 4) {
                ForEach(summary.facts) { fact in
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                        Text(fact.label)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .frame(minWidth: 78, alignment: .leading)
                        Text(fact.value)
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg)
                            .multilineTextAlignment(.leading)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if !summary.sha256.isEmpty {
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                        Text("sha256")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .frame(minWidth: 78, alignment: .leading)
                        Text(String(summary.sha256.prefix(12)))
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }

            if let exitCode = summary.exitCode {
                ExitCodeBadge(exitCode: exitCode)
            }
        }
        .padding(AgentFlowSpace.u3)
        .background(shape.fill(palette.s2))
        .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.lg, color: palette.hl))
        .overlay(shape.strokeBorder(palette.fg.opacity(0.20), lineWidth: 1))
    }
}

public struct BotProseCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let agentName: String
    private let text: String
    private let fallbackNotice: String?

    public init(agentName: String, text: String, fallbackNotice: String? = nil) {
        self.agentName = agentName
        self.text = text
        self.fallbackNotice = fallbackNotice
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("봇이 쓴 글 (참고용, 판단 근거 아님) · \(agentName)")
                    .font(AgentFlowFont.monoXxs)
                    .tracking(0.8)
                    .foregroundStyle(palette.fg4)
                Spacer(minLength: 0)
            }

            if let fallbackNotice {
                Text(fallbackNotice)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.refusal)
            }

            Text(verbatim: text)
                .font(AgentFlowFont.monoSmall)
                .lineSpacing(4)
                .foregroundStyle(palette.fg3)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(AgentFlowSpace.u3)
        .background(shape.fill(palette.fg.opacity(0.04)))
        .overlay(
            shape.strokeBorder(
                palette.fg.opacity(0.22),
                style: StrokeStyle(lineWidth: 1, dash: [5, 4])
            )
        )
    }
}
