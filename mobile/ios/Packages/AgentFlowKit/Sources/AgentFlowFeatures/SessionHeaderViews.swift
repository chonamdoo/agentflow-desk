import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct SessionHeaderTitle: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let subtitle: String
    let onOpenHost: (() -> Void)?

    var body: some View {
        let cleanSubtitle = subtitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let accessibilitySummary = cleanSubtitle.isEmpty ? title : "\(title), \(cleanSubtitle)"
        if let onOpenHost {
            Button(action: onOpenHost) { titleBlock(cleanSubtitle: cleanSubtitle, showsChevron: true) }
                .buttonStyle(.plain)
                .accessibilityLabel(accessibilitySummary)
                .accessibilityHint("대화 정보와 연결된 컴퓨터 상태를 엽니다.")
                .accessibilityIdentifier("session-header-host")
        } else {
            titleBlock(cleanSubtitle: cleanSubtitle, showsChevron: false)
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
        }
    }

    private func titleBlock(cleanSubtitle: String, showsChevron: Bool) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u0_5) {
                Text(title)
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
                if showsChevron && cleanSubtitle.isEmpty {
                    Image(systemName: "chevron.right")
                        .font(.system(size: AgentFlowLegacyTypeSize.v9, weight: .semibold))
                        .foregroundStyle(palette.fg4)
                        .accessibilityHidden(true)
                }
            }
            if !cleanSubtitle.isEmpty {
                HStack(spacing: AgentFlowSpace.u0_5) {
                    Text(cleanSubtitle)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg4)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if showsChevron {
                        Image(systemName: "chevron.right")
                            .font(.system(size: AgentFlowLegacyTypeSize.v9, weight: .semibold))
                            .foregroundStyle(palette.fg4)
                            .accessibilityHidden(true)
                    }
                }
            }
        }
        .frame(minHeight: AgentFlowComponentSize.composerButton)
        .contentShape(Rectangle())
    }
}

struct SessionInfoSummary: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    let session: ProjectSessionSummary?
    let permission: ComposerPermissionDisplay

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                StatusPill(text: session?.statusLabelKo ?? "대기", tone: session?.statusTone ?? .idle)
                if let linkedCardState = session?.linkedCardState {
                    CardStateBadge(state: linkedCardState)
                }
                if let provider = session?.provider {
                    KindTag(ComposerModelFormatters.providerDisplayName(provider, providers: providers))
                }
                if let model = session?.model {
                    KindTag(model)
                }
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Text("실행 권한")
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg)
                    Spacer(minLength: AgentFlowSpace.u2)
                    Text(permission.value)
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg2)
                }
                Text(permission.detail)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("session-autonomy")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
