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
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "checkmark.shield.fill")
                    .foregroundStyle(palette.sealed)
                    .font(.system(size: 13, weight: .semibold))
                Text("AgentFlow 검증 요약")
                    .font(AgentFlowFont.xxxs)
                    .tracking(0.8)
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
                if !summary.title.isEmpty {
                    CardStateBadge(state: summary.cardState)
                }
            }

            if !summary.title.isEmpty {
                Text(summary.title)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
            }

            VStack(spacing: AgentFlowSpace.u2) {
                ForEach(summary.facts) { fact in
                    HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                        Text(fact.label)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .frame(minWidth: 76, alignment: .leading)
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
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .frame(minWidth: 76, alignment: .leading)
                        Text(String(summary.sha256.prefix(12)))
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.sealed)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                    .fill(palette.s2)
            )

            if let exitCode = summary.exitCode {
                ExitCodeBadge(exitCode: exitCode)
            }
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard(elevated: true)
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
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "text.bubble")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(palette.fg3)
                Text("봇이 쓴 글 (참고용, 판단 근거 아님) · \(agentName)")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
            }

            if let fallbackNotice {
                Text(fallbackNotice)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.refusal)
            }

            Text(verbatim: text)
                .font(AgentFlowFont.mono)
                .foregroundStyle(palette.fg2)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(AgentFlowSpace.u3)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.sunk)
        )
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .strokeBorder(
                    palette.line2,
                    style: StrokeStyle(lineWidth: 1, dash: [5, 4])
                )
        )
    }
}
