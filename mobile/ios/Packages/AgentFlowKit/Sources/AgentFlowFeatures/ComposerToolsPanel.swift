import AgentFlowDesignSystem
import SwiftUI

struct ComposerToolsPanel<Content: View>: View {
    let close: () -> Void
    @ViewBuilder let content: () -> Content
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .headline) private var titleSize = AgentFlowTypeSize.title

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("입력 도구")
                    .font(.system(size: titleSize, weight: .bold))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                Button(action: close) {
                    Image(systemName: "xmark")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                        .frame(width: AgentFlowComponentSize.controlLg, height: AgentFlowComponentSize.controlLg)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("닫기")
                .accessibilityIdentifier("composer-tools-close")
            }
            .padding(.leading, ComposerLayoutMetrics.toolInset + AgentFlowSpace.u1)
            .padding(.trailing, ComposerLayoutMetrics.toolInset)
            .padding(.top, AgentFlowSpace.u2)
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    content()
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, ComposerLayoutMetrics.toolInset)
                .padding(.bottom, AgentFlowSpace.u4)
            }
        }
        .foregroundStyle(palette.fg)
        .tint(palette.fg)
        .background(palette.s1)
        .presentationBackground(palette.s1)
        .presentationDetents([.fraction(AgentFlowLayout.composerToolsFraction), .large])
        .presentationContentInteraction(.scrolls)
        .presentationCornerRadius(AgentFlowRadius.xl2)
        .presentationDragIndicator(.hidden)
    }
}

struct ComposerToolRow: View {
    let title: String
    let icon: String
    var shortcut: String?
    let select: () -> Void
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .body) private var labelSize = AgentFlowTypeSize.ui

    var body: some View {
        Button(action: select) {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: icon)
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                    .frame(width: AgentFlowComponentSize.iconLg)
                    .accessibilityHidden(true)
                Text(title)
                    .font(.system(size: labelSize, weight: .semibold))
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if let shortcut {
                    Text(shortcut)
                        .font(AgentFlowFont.mono)
                        .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg2)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u1)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
    }
}

extension HomeComposerQuickAction {
    var isComposerShortcut: Bool {
        switch destination {
        case .openBots, .chooseProject, .openMaterials, .openPair: true
        case .fillPrompt, .openConfirmations, .openProjects: false
        }
    }
}
