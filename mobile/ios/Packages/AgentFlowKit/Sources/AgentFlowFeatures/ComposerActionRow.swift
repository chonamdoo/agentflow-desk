import AgentFlowDesignSystem
import SwiftUI

struct ComposerCircleFace<Icon: View>: View {
    let fill: Color
    @ViewBuilder let icon: () -> Icon

    var body: some View {
        icon()
            .frame(width: ComposerLayoutMetrics.buttonTouchTarget, height: ComposerLayoutMetrics.buttonTouchTarget)
            .background(fill, in: Circle())
            .contentShape(Rectangle())
    }
}

struct ComposerActionRow<Reply: View, Primary: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var width = ComposerLayoutMetrics.maxWidth
    let showTools: Bool
    let toolsID: String
    let onTools: () -> Void
    let model: UnifiedComposerModelConfig?
    @ViewBuilder let reply: () -> Reply
    @ViewBuilder let primary: () -> Primary

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let compact = typeSize.isAccessibilitySize || width < ComposerLayoutMetrics.modelLabelMinWidth
        HStack(spacing: AgentFlowSpace.u2) {
            if showTools {
                Button(action: onTools) {
                    ComposerCircleFace(fill: palette.s2) {
                        Image(systemName: "plus")
                            .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                            .foregroundStyle(palette.fg)
                    }
                }
                .buttonStyle(TactilePillButtonStyle())
                .background(
                    GeometryReader { proxy in
                        Color.clear.preference(
                            key: ComposerActionFramePreferenceKey.self,
                            value: ["composer-plus": proxy.frame(in: .global)]
                        )
                    }
                )
                .accessibilityLabel("입력 도구")
                .accessibilityIdentifier(toolsID)
                .layoutPriority(1)
            }
            reply()
            if let model {
                if let target = model.target {
                    ComposerModelPicker(
                        repository: model.repository,
                        target: target,
                        currentModel: model.currentModel,
                        selection: model.selection,
                        compact: compact,
                        showEffort: !compact && width >= ComposerLayoutMetrics.effortPickerMinWidth
                    )
                    .composerDisabled(model.isDisabled)
                } else {
                    let fallbackTitle = ComposerModelFormatters.chipTitle(selection: model.selection.wrappedValue, current: model.currentModel)
                    ComposerModelControlLabel(
                        title: fallbackTitle,
                        compact: compact,
                        isDisabled: true
                    )
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("대화 모델")
                    .accessibilityValue(fallbackTitle)
                    .accessibilityIdentifier("composer-model-chip")
                    .composerDisabled(true)
                }
            }
            Spacer(minLength: 0)
            primary()
                .layoutPriority(1)
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }
}
