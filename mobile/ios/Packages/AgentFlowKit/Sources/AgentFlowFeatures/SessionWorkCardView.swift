import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct SessionWorkCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    let rows: [SessionWorkRow]
    @State private var expanded: Bool

    init(rows: [SessionWorkRow], expanded: Bool = false) {
        self.rows = rows
        _expanded = State(initialValue: expanded)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        DisclosureGroup(isExpanded: $expanded) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                ForEach(rows) { row in
                    SessionWorkLineView(row: row)
                }
            }
            .padding(.top, AgentFlowSpace.u1)
        } label: {
            Text(SessionWorkRow.headline(rows))
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        }
        .tint(palette.fg3)
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("session-work-card")
    }
}

private struct SessionWorkLineView: View {
    @Environment(\.colorScheme) private var colorScheme
    let row: SessionWorkRow
    @State private var expanded = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if row.detail.isEmpty {
            title(palette)
        } else {
            DisclosureGroup(isExpanded: $expanded) {
                Text(row.detail)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg2)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } label: {
                title(palette)
            }
            .tint(palette.fg3)
        }
    }

    private func title(_ palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text([row.title, row.status].filter { !$0.isEmpty }.joined(separator: " · "))
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.badgeTextColor(for: row.isFailed ? .failed : .idle, isDark: colorScheme == .dark))
                .fixedSize(horizontal: false, vertical: true)
            if !row.summary.isEmpty {
                Text(row.summary)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}
