import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct CompletionCheckList: View {
    let entries: [CompletionCheckEntry]

    var body: some View {
        ForEach(entries) { entry in
            switch entry {
            case .check(let check): CompletionCheckCard(check: check)
            case .sent(let sent): AutomaticReturnLine(sent: sent)
            }
        }
    }
}

struct AutomaticReturnLine: View {
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .footnote) private var textSize = AgentFlowTypeSize.xxs
    let sent: AutomaticReturn

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u3) {
            line(palette)
            Text(sent.words)
                .font(.system(size: textSize))
                .foregroundStyle(palette.fg2)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .layoutPriority(1)
            line(palette)
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(sent.words)
        .accessibilityIdentifier("automatic-return-\(sent.id)")
    }

    private func line(_ palette: AgentFlowPalette) -> some View {
        Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline).frame(maxWidth: .infinity)
    }
}

struct CompletionCheckCard: View {
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .headline) private var titleSize = AgentFlowTypeSize.ui
    @ScaledMetric(relativeTo: .footnote) private var textSize = AgentFlowTypeSize.xxs
    let check: CompletionCheck

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shown = CompletionCheckPresentation(check)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
                text(shown.title, .system(size: titleSize, weight: .semibold), palette.fg)
                Spacer(minLength: 0)
                StatusPill(text: shown.badge, tone: shown.tone)
            }
            if let detail = shown.detail {
                text(detail, .system(size: textSize), palette.fg2)
            }
            ForEach(Array(shown.failures.enumerated()), id: \.offset) { _, row in
                AgentFlowGroupedRowDivider(leadingInset: 0)
                HStack(spacing: AgentFlowSpace.u3) {
                    label(row, .system(size: textSize, design: .monospaced), palette)
                    Spacer(minLength: 0)
                    StatusPill(text: row.value, tone: .failed)
                }
            }
            ForEach(Array(shown.cost.enumerated()), id: \.offset) { _, row in
                AgentFlowGroupedRowDivider(leadingInset: 0)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: AgentFlowSpace.u3) {
                        label(row, .system(size: textSize), palette).fixedSize()
                        Spacer(minLength: 0)
                        text(row.value, .system(size: textSize), palette.fg2).fixedSize()
                    }
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        label(row, .system(size: textSize), palette)
                        text(row.value, .system(size: textSize), palette.fg2)
                    }
                }
            }
        }
        .padding(AgentFlowSpace.u3_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(shown.spoken)
        .accessibilityIdentifier("completion-check-\(check.id)")
    }

    private func label(_ row: CompletionCheckRow, _ font: Font, _ palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
            text(row.title, font, palette.fg)
            if let note = row.note {
                text(note, .system(size: textSize), palette.fg2)
            }
        }
    }

    private func text(_ words: String, _ font: Font, _ color: Color) -> some View {
        Text(words).font(font).foregroundStyle(color).fixedSize(horizontal: false, vertical: true)
    }
}
