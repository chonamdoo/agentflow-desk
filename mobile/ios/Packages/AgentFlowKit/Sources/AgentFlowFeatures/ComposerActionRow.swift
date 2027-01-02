import AgentFlowDesignSystem
import AgentFlowDomain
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

struct ComposerActionRow<LeadingAfterTools: View, Trailing: View, Mic: View, Primary: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.naraLayoutTier) private var layoutTier
    @Environment(\.composerAccountDirectory) private var accountDirectory
    @Environment(\.providerDirectory) private var providers
    @State private var width = ComposerLayoutMetrics.maxWidth
    let showTools: Bool
    let toolsID: String
    let onTools: () -> Void
    let model: UnifiedComposerModelConfig?
    @ViewBuilder let leadingAfterTools: () -> LeadingAfterTools
    @ViewBuilder let trailing: () -> Trailing
    @ViewBuilder let mic: () -> Mic
    @ViewBuilder let primary: () -> Primary

    init(
        showTools: Bool,
        toolsID: String,
        onTools: @escaping () -> Void,
        model: UnifiedComposerModelConfig?,
        @ViewBuilder leadingAfterTools: @escaping () -> LeadingAfterTools,
        @ViewBuilder trailing: @escaping () -> Trailing,
        @ViewBuilder mic: @escaping () -> Mic,
        @ViewBuilder primary: @escaping () -> Primary
    ) {
        self.showTools = showTools
        self.toolsID = toolsID
        self.onTools = onTools
        self.model = model
        self.leadingAfterTools = leadingAfterTools
        self.trailing = trailing
        self.mic = mic
        self.primary = primary
    }

    init(
        showTools: Bool,
        toolsID: String,
        onTools: @escaping () -> Void,
        model: UnifiedComposerModelConfig?,
        @ViewBuilder trailing: @escaping () -> Trailing,
        @ViewBuilder mic: @escaping () -> Mic,
        @ViewBuilder primary: @escaping () -> Primary
    ) where LeadingAfterTools == EmptyView {
        self.showTools = showTools
        self.toolsID = toolsID
        self.onTools = onTools
        self.model = model
        self.leadingAfterTools = { EmptyView() }
        self.trailing = trailing
        self.mic = mic
        self.primary = primary
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let compact = typeSize.isAccessibilitySize || width < ComposerLayoutMetrics.modelLabelMinWidth
        let attachIconSize = layoutTier == .phone ? AgentFlowComponentSize.iconMd : AgentFlowComponentSize.iconLg
        HStack(spacing: AgentFlowSpace.u2) {
            if showTools {
                Button(action: onTools) {
                    ComposerCircleFace(fill: .clear) {
                        ShellActionSymbol("plus", size: attachIconSize)
                            .foregroundStyle(palette.fg3)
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
            leadingAfterTools()
            Spacer(minLength: 0)
            if let model {
                if let target = model.target {
                    ComposerModelPicker(
                        repository: model.repository,
                        target: target,
                        currentProvider: model.currentProvider,
                        currentAccountId: model.currentAccountId,
                        currentHostLoginInUse: model.currentHostLoginInUse,
                        currentModel: model.currentModel,
                        currentServiceTier: model.currentServiceTier,
                        autonomy: model.autonomy,
                        selection: model.selection,
                        compact: compact
                    )
                    .composerDisabled(model.isDisabled)
                } else {
                    let fallbackTitle = ComposerModelFormatters.chipTitle(
                        selection: model.selection.wrappedValue,
                        current: model.currentModel,
                        currentServiceTier: model.currentServiceTier,
                        accountDirectory: accountDirectory,
                        providers: providers
                    )
                    let fallbackProvider = [model.selection.wrappedValue?.provider, model.currentProvider]
                        .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                        .first { !$0.isEmpty }
                    let fallbackUsesSelection = model.selection.wrappedValue.map { !$0.isDefaultReset } ?? false
                    let fallbackAccountId = model.selection.wrappedValue.flatMap {
                        $0.isDefaultReset ? nil : $0.accountId
                    } ?? model.currentAccountId
                    let fallbackHostLoginInUse: Bool = {
                        if fallbackUsesSelection {
                            let selectedProvider = model.selection.wrappedValue.map { providers.key(for: $0.provider) } ?? ""
                            let sessionProvider = model.currentProvider.map { providers.key(for: $0) } ?? ""
                            return selectedProvider == sessionProvider
                                && ComposerAccountChipState.isExplicitSessionHostDefault(
                                    currentProvider: model.currentProvider,
                                    currentAccountId: model.currentAccountId,
                                    directory: accountDirectory,
                                    providers: providers,
                                    currentHostLoginInUse: model.currentHostLoginInUse
                                )
                        }
                        return model.currentHostLoginInUse
                            && (model.currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty != false)
                    }()
                    let fallbackState = ComposerAccountChipState.resolve(
                        selection: model.selection.wrappedValue,
                        currentProvider: model.currentProvider,
                        currentAccountId: model.currentAccountId,
                        directory: accountDirectory,
                        providers: providers,
                        currentHostLoginInUse: model.currentHostLoginInUse
                    )
                    ComposerModelControlLabel(
                        title: fallbackTitle,
                        provider: fallbackProvider,
                        accountId: fallbackAccountId,
                        currentHostLoginInUse: fallbackHostLoginInUse,
                        isModelSelection: fallbackUsesSelection,
                        compact: compact,
                        isDisabled: true,
                        accountDirectoryOverride: accountDirectory
                    )
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(fallbackState.badgeKind == .none ? "대화 모델" : "모델과 계정 선택")
                    .accessibilityValue(fallbackState.summaryText(modelTitle: fallbackTitle))
                    .accessibilityIdentifier("composer-model-chip")
                    .composerDisabled(true)
                }
            }
            trailing()
            mic()
                .layoutPriority(1)
            primary()
                .layoutPriority(1)
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }
}
