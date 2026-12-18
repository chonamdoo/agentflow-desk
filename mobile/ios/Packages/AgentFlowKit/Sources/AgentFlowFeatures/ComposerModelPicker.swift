import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum ComposerModelFormatters {
    static func chipTitle(selection: ComposerModel?, current: String?) -> String {
        if selection?.isDefaultReset == true {
            return "기본 모델"
        }
        let normalizedCurrent: String? = {
            guard let trimmed = current?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !trimmed.isEmpty,
                  !ComposerModel.isDefaultModelName(trimmed) else {
                return nil
            }
            return trimmed
        }()
        let values = [selection?.label, selection?.model, normalizedCurrent]
        return values.compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty } ?? "기본 모델"
    }

    static func defaultOptionSubtitle(currentModel: String?) -> String {
        guard let trimmed = currentModel?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty,
              !ComposerModel.isDefaultModelName(trimmed) else {
            return "호스트 기본 설정"
        }
        return "호스트 기본 설정 · \(trimmed)"
    }

    static func defaultOptionSelection(
        target: ComposerModelTarget,
        currentProvider: String?
    ) -> ComposerModel? {
        switch target {
        case .session:
            guard let provider = currentProvider?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !provider.isEmpty else {
                return nil
            }
            return ComposerModel.defaultReset(provider: provider)
        case .bot:
            return nil
        }
    }

    static func activeModelWithEfforts(selection: ComposerModel?, models: [ComposerModel]?) -> ComposerModel? {
        guard let selection, !selection.isDefaultReset else { return nil }
        if let matched = models?.first(where: { ComposerModelFormatters.matchesModel(selection, $0) }) {
            let validEffort = selection.effort.flatMap { candidate in
                matched.efforts.contains(where: { $0.caseInsensitiveCompare(candidate) == .orderedSame })
                    ? candidate
                    : nil
            }
            let hydrated = ComposerModel(
                accountId: matched.accountId,
                provider: matched.provider,
                model: matched.model,
                label: matched.label,
                providerLabel: matched.providerLabel,
                efforts: matched.efforts,
                defaultEffort: matched.defaultEffort,
                effort: validEffort,
                clearEffort: selection.clearEffort
            )
            return hydrated.efforts.isEmpty ? nil : hydrated
        }
        return selection.efforts.isEmpty ? nil : selection
    }

    static func providerDisplayName(_ provider: String, providerLabel: String? = nil) -> String {
        if let serverLabel = providerLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !serverLabel.isEmpty {
            return serverLabel
        }
        switch provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "claude", "claude-code":
            return "Claude"
        case "codex":
            return "Codex"
        case "agy", "antigravity":
            return "Antigravity"
        default:
            let trimmed = provider.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? "기타" : trimmed
        }
    }

    static func effortLabelKo(_ effort: String?) -> String {
        switch effort?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? "" {
        case "":
            return "기본"
        case "low":
            return "낮음"
        case "medium":
            return "보통"
        case "high":
            return "높음"
        case "xhigh":
            return "매우 높음"
        case "max":
            return "최대"
        default:
            return effort?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "기본"
        }
    }

    static func effortCaptionKo(_ effort: String?) -> String {
        switch effort?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? "" {
        case "":
            return "모델 기본 추론 강도를 사용합니다"
        case "low":
            return "빠른 응답에 집중합니다"
        case "medium":
            return "속도와 정확도의 균형을 맞춥니다"
        case "high":
            return "깊은 추론으로 정확도를 높입니다"
        case "xhigh":
            return "복잡한 문제에 더 오래 생각합니다"
        case "max":
            return "가장 높은 수준으로 추론합니다"
        default:
            return "선택한 추론 강도를 적용합니다"
        }
    }

    static func groupedByProvider(_ models: [ComposerModel]) -> [(provider: String, models: [ComposerModel])] {
        let order: [String: Int] = ["claude": 0, "codex": 1, "agy": 2]
        let grouped = Dictionary(grouping: models) {
            $0.provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
        return grouped.keys
            .sorted { lhs, rhs in
                let leftRank = order[lhs] ?? Int.max
                let rightRank = order[rhs] ?? Int.max
                if leftRank != rightRank {
                    return leftRank < rightRank
                }
                return lhs < rhs
            }
            .map { key in (provider: key, models: grouped[key] ?? []) }
    }

    static func resolvedSelection(option: ComposerModel, current: ComposerModel?) -> ComposerModel {
        guard !option.efforts.isEmpty else {
            return option.preservingDefaultEffortState()
        }
        if let current,
           current.accountId == option.accountId,
           current.model == option.model,
           let currentEffort = current.effort,
           option.efforts.contains(where: { $0.caseInsensitiveCompare(currentEffort) == .orderedSame }) {
            return option.withEffort(currentEffort)
        }
        if let defaultEffort = option.defaultEffort,
           option.efforts.contains(where: { $0.caseInsensitiveCompare(defaultEffort) == .orderedSame }) {
            return option.withEffort(defaultEffort)
        }
        return option.preservingDefaultEffortState()
    }

    static func reconcileSelection(_ selection: ComposerModel?, catalog: [ComposerModel]) -> ComposerModel? {
        guard let selection, !selection.isDefaultReset else { return nil }
        guard let matched = catalog.first(where: { matchesModel(selection, $0) }) else {
            return nil
        }
        let validEffort = selection.effort.flatMap { candidate in
            matched.efforts.contains(where: { $0.caseInsensitiveCompare(candidate) == .orderedSame })
                ? candidate
                : nil
        }
        let shouldClear = validEffort == nil && (selection.clearEffort || selection.effort != nil)
        let reconciled = ComposerModel(
            accountId: matched.accountId,
            provider: matched.provider,
            model: matched.model,
            label: matched.label,
            providerLabel: matched.providerLabel,
            efforts: matched.efforts,
            defaultEffort: matched.defaultEffort,
            effort: validEffort,
            clearEffort: shouldClear
        )
        return reconciled == selection ? nil : reconciled
    }

    static func matchesModel(_ lhs: ComposerModel?, _ rhs: ComposerModel) -> Bool {
        guard let lhs, !lhs.isDefaultReset else { return false }
        return lhs.accountId == rhs.accountId && lhs.model == rhs.model
    }
}

struct ComposerModelChipLabel: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let isDisabled: Bool
    var isEmphasized: Bool = false
    var isEffort: Bool = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(alignment: .center, spacing: AgentFlowSpace.u1) {
            if !isEffort {
                Image(systemName: "cpu")
                    .font(.system(size: AgentFlowComponentSize.iconSm))
                    .foregroundStyle(palette.fg2)
                    .accessibilityHidden(true)
                    .fixedSize()
            }
            Text(title)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(isEmphasized ? palette.accentTintInk : palette.fg)
                .lineLimit(1)
                .truncationMode(.tail)
            Image(systemName: "chevron.down")
                .font(.system(size: AgentFlowLegacyTypeSize.v9, weight: .semibold))
                .foregroundStyle(palette.fg3)
                .fixedSize()
                .background(
                    GeometryReader { proxy in
                        Color.clear.preference(
                            key: ComposerActionFramePreferenceKey.self,
                            value: [isEffort ? "composer-effort-chevron" : "composer-model-chevron": proxy.frame(in: .global)]
                        )
                    }
                )
        }
        .padding(.horizontal, AgentFlowSpace.u1_5)
        .frame(minWidth: ComposerLayoutMetrics.buttonTouchTarget, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
        .background(
            GeometryReader { proxy in
                Color.clear.preference(
                    key: ComposerActionFramePreferenceKey.self,
                    value: [isEffort ? "composer-effort-chip-box" : "composer-model-chip-box": proxy.frame(in: .global)]
                )
            }
        )
        .opacity(isDisabled ? 0.55 : 1.0)
    }
}

struct ComposerModelControlLabel: View {
    let title: String
    let compact: Bool
    let isDisabled: Bool
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        if compact {
            Image(systemName: "slider.horizontal.3")
                .font(.system(size: AgentFlowComponentSize.iconLg, weight: .semibold))
                .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg2)
                .opacity(isDisabled ? 0.55 : 1)
                .frame(
                    width: AgentFlowComponentSize.composerCompactButton,
                    height: AgentFlowComponentSize.composerCompactButton
                )
                .contentShape(Rectangle())
                .accessibilityLabel(title)
                .background(
                    GeometryReader { proxy in
                        Color.clear.preference(
                            key: ComposerActionFramePreferenceKey.self,
                            value: ["composer-model-chip-box": proxy.frame(in: .global)]
                        )
                    }
                )
        } else {
            ComposerModelChipLabel(title: title, isDisabled: isDisabled)
                .contentShape(Rectangle())
        }
    }
}

struct ComposerModelPicker: View {
    let repository: any ComposerModelRepository
    let target: ComposerModelTarget
    var currentProvider: String? = nil
    let currentModel: String?
    @Binding var selection: ComposerModel?
    var compact = false
    var showEffort = true

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    @State private var presented = false
    @State private var effortPresented = false
    @State private var models: [ComposerModel]?
    @State private var error: String?

    var body: some View {
        let chipTitle = ComposerModelFormatters.chipTitle(selection: selection, current: currentModel)
        HStack(spacing: AgentFlowSpace.u1_5) {
            Button {
                models = nil
                error = nil
                presented = true
            } label: {
                ComposerModelControlLabel(title: chipTitle, compact: compact, isDisabled: !isEnabled)
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel("대화 모델")
            .accessibilityValue(chipTitle)
            .accessibilityHint(!showEffort && selection?.efforts.isEmpty == false ? "모델과 추론 강도를 선택합니다" : "모델을 선택합니다")
            .accessibilityIdentifier("composer-model-chip")

            if showEffort, let activeSelection = selection, !activeSelection.isDefaultReset, !activeSelection.efforts.isEmpty {
                let effortTitle = ComposerModelFormatters.effortLabelKo(activeSelection.effort)
                Button {
                    effortPresented = true
                } label: {
                    ComposerModelChipLabel(
                        title: effortTitle,
                        isDisabled: !isEnabled,
                        isEmphasized: activeSelection.effort != nil,
                        isEffort: true
                    )
                    .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityLabel("추론 강도")
                .accessibilityValue(effortTitle)
                .accessibilityIdentifier("composer-effort-chip")
            }
        }
        .sheet(isPresented: $presented) {
            ComposerModelSheet(
                target: target,
                currentProvider: currentProvider,
                currentModel: currentModel,
                selection: $selection,
                models: models,
                error: error,
                onClose: { presented = false }
            )
            .presentationDetents([.fraction(0.75), .large])
            .presentationContentInteraction(.scrolls)
            .presentationDragIndicator(.visible)
            .presentationCornerRadius(AgentFlowRadius.xl2)
            .task {
                do {
                    let loaded = try await repository.fetchComposerModels(for: target)
                    models = loaded
                    if let reconciled = ComposerModelFormatters.reconcileSelection(selection, catalog: loaded) {
                        selection = reconciled
                    }
                } catch DomainError.serverRefused(let code, _) where code == "http_404" {
                    models = []
                } catch {
                    if !Task.isCancelled {
                        self.error = (error as? DomainError)?.userFacingMessageKo ?? error.localizedDescription
                    }
                }
            }
        }
        .sheet(isPresented: $effortPresented) {
            if let activeSelection = selection, !activeSelection.efforts.isEmpty {
                ComposerEffortSheet(
                    selectedModel: activeSelection,
                    onSelectEffort: { nextEffort in
                        selection = activeSelection.withEffort(nextEffort)
                        effortPresented = false
                    },
                    onClose: { effortPresented = false }
                )
                .presentationDetents([.medium, .large])
                .presentationContentInteraction(.scrolls)
                .presentationDragIndicator(.visible)
                .presentationCornerRadius(AgentFlowRadius.xl2)
            }
        }
    }
}

private struct ComposerModelSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let target: ComposerModelTarget
    let currentProvider: String?
    let currentModel: String?
    @Binding var selection: ComposerModel?
    let models: [ComposerModel]?
    let error: String?
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    if let error {
                        RefusalNoticeBanner(title: "모델 목록을 불러오지 못했습니다", detail: error)
                    }

                    if let active = ComposerModelFormatters.activeModelWithEfforts(selection: selection, models: models) {
                        effortSection(active: active, palette: palette)
                    }

                    optionCard(
                        title: "기본 모델",
                        subtitle: ComposerModelFormatters.defaultOptionSubtitle(currentModel: currentModel),
                        isSelected: selection == nil || selection?.isDefaultReset == true,
                        palette: palette
                    ) {
                        selection = ComposerModelFormatters.defaultOptionSelection(
                            target: target,
                            currentProvider: currentProvider
                        )
                        onClose()
                    }

                    if let models {
                        if models.isEmpty && error == nil {
                            Text("호스트에 사용 가능한 구독 모델이 없습니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .padding(AgentFlowSpace.u3)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .agentFlowCard(cornerRadius: AgentFlowRadius.lg)
                        }
                        ForEach(ComposerModelFormatters.groupedByProvider(models), id: \.provider) { group in
                            let groupTitle = ComposerModelFormatters.providerDisplayName(
                                group.provider,
                                providerLabel: group.models.first?.providerLabel
                            )
                            providerHeader(
                                title: groupTitle,
                                count: group.models.count,
                                palette: palette
                            )
                            ForEach(group.models, id: \.self) { model in
                                let isSelected = ComposerModelFormatters.matchesModel(selection, model)
                                let providerName = ComposerModelFormatters.providerDisplayName(
                                    model.provider,
                                    providerLabel: model.providerLabel
                                )
                                let subtitle: String = {
                                    if isSelected, let chosen = selection?.effort, !chosen.isEmpty {
                                        return "\(providerName) · 추론 강도: \(ComposerModelFormatters.effortLabelKo(chosen))"
                                    }
                                    if !model.efforts.isEmpty {
                                        return "\(providerName) · 추론 강도 선택 가능"
                                    }
                                    return providerName
                                }()
                                optionCard(
                                    title: model.label,
                                    subtitle: subtitle,
                                    isSelected: isSelected,
                                    palette: palette
                                ) {
                                    selection = ComposerModelFormatters.resolvedSelection(
                                        option: model,
                                        current: selection
                                    )
                                    onClose()
                                }
                            }
                        }
                    } else if error == nil {
                        ProgressView()
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, AgentFlowSpace.u5)
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .scrollBounceBehavior(.basedOnSize)
            .screenBackground(palette)
            .navigationTitle("모델 선택")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(action: onClose) {
                        Image(systemName: "xmark")
                            .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                            .foregroundStyle(palette.fg2)
                    }
                    .accessibilityLabel("닫기")
                }
            }
        }
    }

    private func providerHeader(title: String, count: Int, palette: AgentFlowPalette) -> some View {
        HStack {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            Spacer(minLength: 0)
            Text("\(count)개")
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg4)
        }
        .padding(.top, AgentFlowSpace.u2)
        .padding(.horizontal, AgentFlowSpace.u1)
    }

    private func effortSection(active: ComposerModel, palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let choices: [String?] = [nil] + active.efforts
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("추론 강도")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: AgentFlowSpace.u2) {
                    ForEach(Array(choices.enumerated()), id: \.offset) { _, choice in
                        let isSelected: Bool = {
                            if let choice {
                                return active.effort?.caseInsensitiveCompare(choice) == .orderedSame
                            }
                            return active.effort == nil
                        }()
                        Button {
                            selection = active.withEffort(choice)
                        } label: {
                            Text(ComposerModelFormatters.effortLabelKo(choice))
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(isSelected ? palette.actionInk : palette.fg2)
                                .padding(.horizontal, AgentFlowSpace.u3)
                                .padding(.vertical, AgentFlowLegacySpace.v7)
                                .background(
                                    Capsule(style: .continuous)
                                        .fill(isSelected ? palette.action : palette.s2)
                                )
                                .overlay(
                                    Capsule(style: .continuous)
                                        .strokeBorder(isSelected ? palette.action : palette.line2, lineWidth: AgentFlowBorder.hairline)
                                )
                                .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                                .contentShape(Capsule(style: .continuous))
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .accessibilityAddTraits(isSelected ? .isSelected : [])
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }

    private func optionCard(
        title: String,
        subtitle: String,
        isSelected: Bool,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return Button(action: action) {
            HStack(spacing: AgentFlowSpace.u3) {
                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                    Text(subtitle)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
                if isSelected {
                    Image(systemName: "checkmark")
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                        .foregroundStyle(palette.action)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: 54, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(
                shape.strokeBorder(isSelected ? palette.action : palette.line2, lineWidth: isSelected ? AgentFlowBorder.focus : AgentFlowBorder.hairline)
            )
            .contentShape(shape)
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

private struct ComposerEffortSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let selectedModel: ComposerModel
    let onSelectEffort: (String?) -> Void
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let choices: [String?] = [nil] + selectedModel.efforts

        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    ForEach(Array(choices.enumerated()), id: \.offset) { _, choice in
                        let isSelected: Bool = {
                            if let choice {
                                return selectedModel.effort?.caseInsensitiveCompare(choice) == .orderedSame
                            }
                            return selectedModel.effort == nil
                        }()
                        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                        Button {
                            onSelectEffort(choice)
                        } label: {
                            HStack(spacing: AgentFlowSpace.u3) {
                                VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                                    Text(ComposerModelFormatters.effortLabelKo(choice))
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    Text(ComposerModelFormatters.effortCaptionKo(choice))
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                }
                                Spacer(minLength: 0)
                                if isSelected {
                                    Image(systemName: "checkmark")
                                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                                        .foregroundStyle(palette.action)
                                }
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .padding(.vertical, AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, minHeight: 54, alignment: .leading)
                            .background(shape.fill(palette.s1))
                            .overlay(
                                shape.strokeBorder(
                                    isSelected ? palette.action : palette.line2,
                                    lineWidth: isSelected ? AgentFlowBorder.focus : AgentFlowBorder.hairline
                                )
                            )
                            .contentShape(shape)
                        }
                        .buttonStyle(TactileCardButtonStyle())
                        .accessibilityAddTraits(isSelected ? .isSelected : [])
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .scrollBounceBehavior(.basedOnSize)
            .screenBackground(palette)
            .navigationTitle("추론 강도")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(action: onClose) {
                        Image(systemName: "xmark")
                            .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                            .foregroundStyle(palette.fg2)
                    }
                    .accessibilityLabel("닫기")
                }
            }
        }
    }
}
