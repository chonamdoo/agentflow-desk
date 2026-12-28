import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// Small uppercase-free section heading used above grouped cards.
struct SectionHeading: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Text(text)
            .font(AgentFlowFont.xxxs.weight(.bold))
            .tracking(0.8)
            .foregroundStyle(palette.fg4)
            .padding(.top, AgentFlowSpace.u3)
            .accessibilityAddTraits(.isHeader)
    }
}

/// Mono key/value rows inside one card.
struct KeyValueCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let rows: [(String, String)]

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: AgentFlowSpace.u1_5) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                    Text(row.0)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .frame(minWidth: 78, alignment: .leading)
                    Text(row.1)
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                }
            }
        }
        .padding(AgentFlowLegacySpace.v15)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }
}

/// Honest empty / disconnected state shown when the server has nothing (or cannot be reached).
struct EmptyStateCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let detail: String
    var actionTitle: String?
    var action: (() -> Void)?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                Image(systemName: "info.circle")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .regular))
                    .foregroundStyle(palette.fg3)
                    .frame(width: AgentFlowComponentSize.iconMd, height: AgentFlowComponentSize.iconMd)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.medium))
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(detail)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if let actionTitle, let action {
                Button(actionTitle, action: action)
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .padding(.top, AgentFlowSpace.u1)
            }
        }
        .padding(.vertical, AgentFlowSpace.u3)
        .padding(.horizontal, AgentFlowSpace.u1)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Navigation-row style card (chevron on the right).
struct NavRowLabel: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    var subtitle: String?
    var monoSubtitle: Bool = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                if let subtitle {
                    Text(subtitle)
                        .font(monoSubtitle ? AgentFlowFont.monoSmall : AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            }
            Spacer(minLength: 0)
            Image(systemName: "chevron.right")
                .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                .foregroundStyle(palette.fg4)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(minHeight: 52)
        .contentShape(Rectangle())
    }
}

extension View {
    func screenBackground(_ palette: AgentFlowPalette, surface: Color? = nil, regions: SafeAreaRegions = .container) -> some View {
        background((surface ?? palette.bg).ignoresSafeArea(regions))
    }
}

extension View {
    /// Raw-address entry: no auto-capitalisation or correction.
    @ViewBuilder
    func urlInputTraits() -> some View {
        #if os(iOS)
        self.textInputAutocapitalization(.never).autocorrectionDisabled()
        #else
        self.autocorrectionDisabled()
        #endif
    }
}
