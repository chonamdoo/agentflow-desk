import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum ComposerModelFormatters {
    static func localizedModelLabel(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.caseInsensitiveCompare("Default (recommended)") == .orderedSame {
            return "기본 (권장)"
        }
        return raw
    }

    static func chipTitle(
        selection: ComposerModel?,
        current: String?,
        currentServiceTier: String? = nil,
        accountDirectory: ComposerAccountDirectory? = nil,
        providers: ProviderDirectory? = nil
    ) -> String {
        if selection?.isDefaultReset == true {
            return "기본 모델"
        }
        let normalizedCurrent: String? = {
            guard let trimmed = current?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !trimmed.isEmpty,
                  !ComposerModel.isDefaultModelName(trimmed) else {
                return nil
            }
            let stripped = strippingUnsafePrefix(trimmed)
            return AccountNameRules.isSafeDisplayName(stripped) ? stripped : nil
        }()
        let baseTitle: String = {
            if let selection {
                let providerName = selection.providerLabel ?? providers?.name(for: selection.provider)
                let accountName = accountDirectory?.account(provider: selection.provider, accountId: selection.accountId)?.displayName
                let rawAccountLabel = accountDirectory?.rawLabel(provider: selection.provider, accountId: selection.accountId)
                let safeModel = AccountNameRules.isSafeDisplayName(selection.model) ? selection.model : (normalizedCurrent ?? "기본 모델")
                return sanitizedModelLabel(
                    selection.label,
                    provider: selection.provider,
                    providerName: providerName,
                    accountName: accountName,
                    rawAccountLabel: rawAccountLabel,
                    fallback: safeModel
                )
            }
            if let normalizedCurrent {
                return sanitizedModelLabel(normalizedCurrent, fallback: "기본 모델")
            }
            return "기본 모델"
        }()
        if let suffix = serviceTierSuffix(selection: selection, currentServiceTier: currentServiceTier) {
            return baseTitle + suffix
        }
        return baseTitle
    }

    static func serviceTierLabelKo(_ tier: ModelServiceTier?) -> String {
        guard let tier else { return "보통" }
        let normalized = tier.id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch normalized {
        case "", "standard":
            return "보통"
        case "fast":
            return "빠름"
        case "ultrafast":
            return "초고속"
        default:
            let trimmedLabel = tier.label.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmedLabel.isEmpty ? tier.id : trimmedLabel
        }
    }

    static func serviceTierLabelKo(id: String?, in model: ComposerModel?) -> String {
        guard let normalized = ModelServiceTier.normalizedSelectedId(id) else {
            return "보통"
        }
        if let matched = model?.serviceTiers.first(where: { $0.matchesId(normalized) }) {
            return serviceTierLabelKo(matched)
        }
        return ModelServiceTier.defaultLabel(for: normalized)
    }

    static func serviceTierSuffix(
        selection: ComposerModel?,
        currentServiceTier: String? = nil
    ) -> String? {
        if let selection {
            guard !selection.isDefaultReset,
                  let tierId = ModelServiceTier.normalizedSelectedId(selection.serviceTier),
                  selection.serviceTiers.contains(where: { $0.matchesId(tierId) }) else {
                return nil
            }
            return " · \(serviceTierLabelKo(id: tierId, in: selection))"
        }
        guard let tierId = ModelServiceTier.normalizedSelectedId(currentServiceTier) else {
            return nil
        }
        return " · \(serviceTierLabelKo(id: tierId, in: nil))"
    }

    static func strippingUnsafePrefix(_ title: String) -> String {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return trimmed }
        let parts = trimmed.components(separatedBy: " · ")
        if parts.count >= 2 {
            var index = 0
            while index < parts.count - 1 {
                let candidate = parts[index].trimmingCharacters(in: .whitespacesAndNewlines)
                if candidate.isEmpty || !AccountNameRules.isSafeDisplayName(candidate) {
                    index += 1
                } else {
                    break
                }
            }
            if index > 0 {
                return parts[index...].joined(separator: " · ")
            }
        }
        return trimmed
    }

    static func strippingSegmentPrefix(_ title: String, matching prefix: String) -> String {
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedPrefix = prefix.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedTitle.isEmpty, !trimmedPrefix.isEmpty else { return trimmedTitle }
        guard let range = trimmedTitle.range(of: trimmedPrefix, options: [.anchored, .caseInsensitive]) else {
            return trimmedTitle
        }
        let after = trimmedTitle[range.upperBound...].drop { $0.isWhitespace }
        guard let separator = after.first, separator == "·" || separator == "•" else {
            return trimmedTitle
        }
        let remainder = after.dropFirst().drop { $0.isWhitespace || $0 == "·" || $0 == "•" }
        let suffix = String(remainder).trimmingCharacters(in: .whitespacesAndNewlines)
        return suffix.isEmpty ? trimmedTitle : suffix
    }

    static func sanitizedModelLabel(
        _ raw: String,
        provider: String? = nil,
        providerName: String? = nil,
        accountName: String? = nil,
        rawAccountLabel: String? = nil,
        fallback: String = "기본 모델"
    ) -> String {
        var current = localizedModelLabel(strippingUnsafePrefix(raw))
        let prefixes = [rawAccountLabel, accountName, providerName, provider]
        for prefix in prefixes {
            guard let prefix, !prefix.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
            current = strippingUnsafePrefix(strippingSegmentPrefix(current, matching: prefix))
        }
        current = strippingUnsafePrefix(current)
        let leadingCleaned = current.drop { $0.isWhitespace || $0 == "·" || $0 == "•" }
        let cleaned = String(leadingCleaned).trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.isEmpty || !AccountNameRules.isSafeDisplayName(cleaned) {
            return AccountNameRules.isSafeDisplayName(fallback) ? localizedModelLabel(fallback) : "기본 모델"
        }
        return localizedModelLabel(cleaned)
    }

    static func shortChipTitle(_ title: String, provider: String?) -> String {
        let trimmedTitle = strippingUnsafePrefix(title)
        guard !trimmedTitle.isEmpty else { return title }
        var remainder = trimmedTitle[...]
        if let token = provider?.trimmingCharacters(in: .whitespacesAndNewlines),
           !token.isEmpty,
           let range = trimmedTitle.range(of: token, options: [.anchored, .caseInsensitive]) {
            let afterPrefix = trimmedTitle[range.upperBound...]
            if let first = afterPrefix.first, first.isWhitespace || first == "·" || first == "•" || first == "-" {
                remainder = afterPrefix
            }
        }
        let cleaned = remainder.drop { $0.isWhitespace || $0 == "·" || $0 == "•" || $0 == "-" }
        let suffix = String(cleaned).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !suffix.isEmpty, suffix.rangeOfCharacter(from: .alphanumerics) != nil else {
            return localizedModelLabel(trimmedTitle)
        }
        return localizedModelLabel(suffix)
    }

    static func displayModelTitle(
        _ model: ComposerModel,
        provider: String,
        providerName: String,
        accountName: String? = nil,
        rawAccountLabel: String? = nil
    ) -> String {
        let safeFallback = AccountNameRules.isSafeDisplayName(model.model) ? model.model : "모델"
        return sanitizedModelLabel(
            model.label,
            provider: provider,
            providerName: providerName,
            accountName: accountName,
            rawAccountLabel: rawAccountLabel,
            fallback: safeFallback
        )
    }

    static func isCatalogDefaultDuplicate(_ model: ComposerModel, provider: String, providerName: String) -> Bool {
        if model.isDefaultReset { return true }
        if ComposerModel.isDefaultModelName(model.model) || ComposerModel.isDefaultModelName(model.label) {
            return true
        }
        let display = displayModelTitle(model, provider: provider, providerName: providerName)
        let normalized = display.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return ComposerModel.isDefaultModelName(display)
            || normalized == "기본 (권장)"
            || normalized == "기본 모델"
            || normalized == "자동"
    }

    static func defaultOptionSubtitle(currentModel: String?) -> String {
        guard let trimmed = currentModel?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty,
              !ComposerModel.isDefaultModelName(trimmed) else {
            return "기본 (권장)"
        }
        let localized = localizedModelLabel(trimmed)
        return localized == "기본 (권장)" ? localized : "기본 (권장) · \(localized)"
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

    static func hydratedSelection(selection: ComposerModel?, models: [ComposerModel]?) -> ComposerModel? {
        guard let selection, !selection.isDefaultReset else { return nil }
        if let matched = models?.first(where: { ComposerModelFormatters.matchesModel(selection, $0) }) {
            let validEffort = selection.effort.flatMap { candidate in
                matched.efforts.contains(where: { $0.caseInsensitiveCompare(candidate) == .orderedSame })
                    ? candidate
                    : nil
            }
            let validServiceTier = selection.serviceTier.flatMap { candidate in
                matched.serviceTiers.contains(where: { $0.matchesId(candidate) })
                    ? candidate
                    : nil
            }
            return ComposerModel(
                accountId: matched.accountId,
                provider: matched.provider,
                model: matched.model,
                label: matched.label,
                providerLabel: matched.providerLabel,
                efforts: matched.efforts,
                defaultEffort: matched.defaultEffort,
                effort: validEffort,
                clearEffort: selection.clearEffort,
                serviceTiers: matched.serviceTiers,
                serviceTier: validServiceTier,
                clearServiceTier: validServiceTier == nil && selection.clearServiceTier
            )
        }
        return selection
    }

    static func activeModelWithEfforts(selection: ComposerModel?, models: [ComposerModel]?) -> ComposerModel? {
        guard let hydrated = hydratedSelection(selection: selection, models: models) else { return nil }
        return hydrated.efforts.isEmpty ? nil : hydrated
    }

    static func matchesCurrentSessionModel(
        _ option: ComposerModel,
        currentProvider: String?,
        currentModel: String?,
        currentAccountId: String? = nil,
        models: [ComposerModel]? = nil,
        currentHostLoginInUse: Bool = false
    ) -> Bool {
        let cleanAccountId = currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasCleanAccountId = cleanAccountId?.isEmpty == false
        let optionProvider = option.provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isExplicitHostLoginSession = currentHostLoginInUse && !hasCleanAccountId
        if isExplicitHostLoginSession {
            guard !optionProvider.isEmpty,
                  ComposerAccountDirectory.isHostDefaultAccountId(option.accountId, provider: optionProvider) else {
                return false
            }
        }
        guard let modelName = currentModel?.trimmingCharacters(in: .whitespacesAndNewlines),
              !modelName.isEmpty,
              !ComposerModel.isDefaultModelName(modelName),
              option.model.caseInsensitiveCompare(modelName) == .orderedSame else {
            return false
        }
        let providerName = currentProvider?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let providerName, !providerName.isEmpty,
           option.provider.caseInsensitiveCompare(providerName) != .orderedSame {
            return false
        }
        if isExplicitHostLoginSession {
            return true
        }
        if let cleanAccountId, !cleanAccountId.isEmpty {
            return option.accountId == cleanAccountId
        }
        if let models {
            var matchingAccounts: Set<String> = [option.accountId]
            for candidate in models where candidate.model.caseInsensitiveCompare(modelName) == .orderedSame {
                if let providerName, !providerName.isEmpty,
                   candidate.provider.caseInsensitiveCompare(providerName) != .orderedSame {
                    continue
                }
                matchingAccounts.insert(candidate.accountId)
                if matchingAccounts.count > 1 {
                    return false
                }
            }
        }
        return true
    }

    static func activeModelWithServiceTiers(
        selection: ComposerModel?,
        currentProvider: String? = nil,
        currentAccountId: String? = nil,
        currentModel: String? = nil,
        currentServiceTier: String? = nil,
        models: [ComposerModel]?,
        currentHostLoginInUse: Bool = false
    ) -> ComposerModel? {
        if let selection {
            guard let hydrated = hydratedSelection(selection: selection, models: models) else { return nil }
            return hydrated.serviceTiers.isEmpty ? nil : hydrated
        }
        guard let matched = models?.first(where: {
            matchesCurrentSessionModel(
                $0,
                currentProvider: currentProvider,
                currentModel: currentModel,
                currentAccountId: currentAccountId,
                models: models,
                currentHostLoginInUse: currentHostLoginInUse
            )
        }), !matched.serviceTiers.isEmpty else {
            return nil
        }
        let validTier = ModelServiceTier.normalizedSelectedId(currentServiceTier).flatMap { candidate in
            matched.serviceTiers.contains(where: { $0.matchesId(candidate) }) ? candidate : nil
        }
        return ComposerModel(
            accountId: matched.accountId,
            provider: matched.provider,
            model: matched.model,
            label: matched.label,
            providerLabel: matched.providerLabel,
            efforts: matched.efforts,
            defaultEffort: matched.defaultEffort,
            effort: nil,
            clearEffort: false,
            serviceTiers: matched.serviceTiers,
            serviceTier: validTier,
            clearServiceTier: false
        )
    }

    static func providerDisplayName(
        _ provider: String,
        providerLabel: String? = nil,
        providers: ProviderDirectory
    ) -> String {
        if let serverLabel = providerLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
           !serverLabel.isEmpty {
            return serverLabel
        }
        let trimmed = provider.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "기타" : providers.name(for: trimmed)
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

    static func groupedByProvider(
        _ models: [ComposerModel],
        providers: ProviderDirectory
    ) -> [(provider: String, models: [ComposerModel])] {
        let grouped = Dictionary(grouping: models) {
            $0.provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
        return grouped.keys
            .sorted { lhs, rhs in
                let leftRank = providers.order(of: lhs)
                let rightRank = providers.order(of: rhs)
                if leftRank != rightRank {
                    return leftRank < rightRank
                }
                return lhs < rhs
            }
            .map { key in (provider: key, models: grouped[key] ?? []) }
    }

    static func visibleGroups(
        _ groups: [(provider: String, models: [ComposerModel])],
        tab: ComposerModelRailTab?,
        query: String,
        favorites: Set<String>,
        name: ((provider: String, models: [ComposerModel])) -> String
    ) -> [(provider: String, models: [ComposerModel])] {
        groups.compactMap { group in
            let matches = group.models.filter { model in
                guard query.isEmpty else {
                    return [model.label, model.model, name(group)].contains { $0.localizedCaseInsensitiveContains(query) }
                }
                switch tab {
                case .favorites: return favorites.contains(ComposerModelFavorites.key(for: model))
                case .provider(let provider), .account(let provider, _): return provider == group.provider
                case nil: return true
                }
            }
            return matches.isEmpty ? nil : (provider: group.provider, models: matches)
        }
    }

    static func resolvedSelection(
        option: ComposerModel,
        current: ComposerModel?,
        currentProvider: String? = nil,
        currentAccountId: String? = nil,
        currentModel: String? = nil,
        currentServiceTier: String? = nil,
        models: [ComposerModel]? = nil,
        currentHostLoginInUse: Bool = false
    ) -> ComposerModel {
        let isSameSelectedModel = current.map { matchesModel($0, option) } ?? false
        let isSameSessionModel = current == nil && matchesCurrentSessionModel(
            option,
            currentProvider: currentProvider,
            currentModel: currentModel,
            currentAccountId: currentAccountId,
            models: models,
            currentHostLoginInUse: currentHostLoginInUse
        )
        let isSameModel = isSameSelectedModel || isSameSessionModel
        let activeTierSource: String? = {
            if let current {
                return current.serviceTier
            }
            return currentServiceTier
        }()
        let hadTier = current?.clearServiceTier == true
            || ModelServiceTier.normalizedSelectedId(activeTierSource) != nil
            || ModelServiceTier.normalizedSelectedId(currentServiceTier) != nil
        let keptServiceTier: String? = isSameModel
            ? ModelServiceTier.normalizedSelectedId(activeTierSource).flatMap { candidate in
                option.serviceTiers.contains(where: { $0.matchesId(candidate) }) ? candidate : nil
            }
            : nil
        let shouldClearTier = (!isSameModel && hadTier) || (keptServiceTier == nil && current?.clearServiceTier == true)
        let applyTier: (ComposerModel) -> ComposerModel = { base in
            if let keptServiceTier {
                return base.withServiceTier(keptServiceTier)
            }
            if shouldClearTier {
                return base.withServiceTier(nil)
            }
            return base
        }
        guard !option.efforts.isEmpty else {
            return applyTier(option.preservingDefaultEffortState())
        }
        let resolvedEffort: String? = {
            if isSameSelectedModel,
               let currentEffort = current?.effort,
               option.efforts.contains(where: { $0.caseInsensitiveCompare(currentEffort) == .orderedSame }) {
                return currentEffort
            }
            if let defaultEffort = option.defaultEffort,
               option.efforts.contains(where: { $0.caseInsensitiveCompare(defaultEffort) == .orderedSame }) {
                return defaultEffort
            }
            return nil
        }()
        let withEffort = resolvedEffort.map { option.withEffort($0) } ?? option.preservingDefaultEffortState()
        return applyTier(withEffort)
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
        let validServiceTier = selection.serviceTier.flatMap { candidate in
            matched.serviceTiers.contains(where: { $0.matchesId(candidate) })
                ? candidate
                : nil
        }
        let shouldClearEffort = validEffort == nil && (selection.clearEffort || selection.effort != nil)
        let shouldClearServiceTier = validServiceTier == nil && (selection.clearServiceTier || selection.serviceTier != nil)
        let reconciled = ComposerModel(
            accountId: matched.accountId,
            provider: matched.provider,
            model: matched.model,
            label: matched.label,
            providerLabel: matched.providerLabel,
            efforts: matched.efforts,
            defaultEffort: matched.defaultEffort,
            effort: validEffort,
            clearEffort: shouldClearEffort,
            serviceTiers: matched.serviceTiers,
            serviceTier: validServiceTier,
            clearServiceTier: shouldClearServiceTier
        )
        return reconciled == selection ? nil : reconciled
    }

    static func matchesModel(_ lhs: ComposerModel?, _ rhs: ComposerModel) -> Bool {
        guard let lhs, !lhs.isDefaultReset else { return false }
        return lhs.accountId == rhs.accountId
            && lhs.provider.caseInsensitiveCompare(rhs.provider) == .orderedSame
            && lhs.model == rhs.model
    }

    static func groupedByAccount(
        _ models: [ComposerModel],
        directory: ComposerAccountDirectory,
        providers: ProviderDirectory,
        accountIdentityProviders: Set<String> = []
    ) -> [ComposerAccountModelGroup] {
        let grouped = Dictionary(grouping: models) {
            AccountKey(provider: $0.provider, accountId: $0.accountId)
        }
        let keys = grouped.keys.filter { key in
            if !directory.hasLoaded { return true }
            if directory.account(provider: key.provider, accountId: key.accountId) != nil { return true }
            let normalized = providers.key(for: key.provider)
            return !directory.hasRegisteredAccount(for: normalized)
                && ComposerAccountDirectory.isHostDefaultAccountId(key.accountId, provider: normalized)
        }
        return keys
            .sorted { lhs, rhs in
                let leftRank = providers.order(of: lhs.provider)
                let rightRank = providers.order(of: rhs.provider)
                if leftRank != rightRank {
                    return leftRank < rightRank
                }
                if lhs.provider != rhs.provider {
                    return lhs.provider < rhs.provider
                }
                let leftAcct = directory.account(provider: lhs.provider, accountId: lhs.accountId)
                let rightAcct = directory.account(provider: rhs.provider, accountId: rhs.accountId)
                let leftPrio = leftAcct?.priority ?? Int.max
                let rightPrio = rightAcct?.priority ?? Int.max
                if leftPrio != rightPrio {
                    return leftPrio < rightPrio
                }
                let leftOrd = leftAcct?.defaultDisplayNumber ?? Int.max
                let rightOrd = rightAcct?.defaultDisplayNumber ?? Int.max
                if leftOrd != rightOrd {
                    return leftOrd < rightOrd
                }
                return lhs.accountId < rhs.accountId
            }
            .map { key in
                let items = grouped[key] ?? []
                let providerName = providerDisplayName(
                    key.provider,
                    providerLabel: items.first?.providerLabel,
                    providers: providers
                )
                let acct = directory.account(provider: key.provider, accountId: key.accountId)
                let providerCount = keys.filter { $0.provider == key.provider }.count
                let isMulti = directory.isMultiAccount(provider: key.provider) || providerCount >= 2
                let showAccountIdentity = isMulti || accountIdentityProviders.contains(providers.key(for: key.provider))
                return ComposerAccountModelGroup(
                    provider: key.provider,
                    accountId: key.accountId,
                    providerName: providerName,
                    account: acct,
                    isMultiAccount: isMulti,
                    showAccountIdentity: showAccountIdentity,
                    models: items
                )
            }
    }

    static func visibleAccountGroups(
        _ groups: [ComposerAccountModelGroup],
        tab: ComposerModelRailTab?,
        query: String,
        favorites: Set<String>,
        directory: ComposerAccountDirectory? = nil
    ) -> [ComposerAccountModelGroup] {
        groups.compactMap { group in
            let matches = group.models.filter { model in
                guard query.isEmpty else {
                    let displayTitle = displayModelTitle(
                        model,
                        provider: group.provider,
                        providerName: group.providerName,
                        accountName: group.displaysAccountName ? group.accountDisplayName : nil,
                        rawAccountLabel: directory?.rawLabel(provider: group.provider, accountId: group.accountId)
                    )
                    return [displayTitle, model.model, group.providerName, group.account?.displayName ?? ""]
                        .contains { $0.localizedCaseInsensitiveContains(query) }
                }
                switch tab {
                case .favorites:
                    return favorites.contains(ComposerModelFavorites.key(for: model))
                case .provider(let provider):
                    return provider == group.provider
                case .account(let provider, let accountId):
                    return provider == group.provider && accountId == group.accountId
                case nil:
                    return false
                }
            }
            guard !matches.isEmpty else { return nil }
            return ComposerAccountModelGroup(
                provider: group.provider,
                accountId: group.accountId,
                providerName: group.providerName,
                account: group.account,
                isMultiAccount: group.isMultiAccount,
                showAccountIdentity: group.showAccountIdentity,
                models: matches
            )
        }
    }
}

struct ComposerAccountModelGroup: Identifiable, Equatable {
    let provider: String
    let accountId: String
    let providerName: String
    let account: ComposerAccountInfo?
    let isMultiAccount: Bool
    var showAccountIdentity: Bool = false
    let models: [ComposerModel]

    var displaysAccountName: Bool {
        isMultiAccount || showAccountIdentity
    }

    var id: String {
        "\(provider)/\(accountId)"
    }

    var badgeKind: ProviderAccountBadgeKind {
        guard isMultiAccount else { return .none }
        guard let badge = account?.badge, !badge.isEmpty else { return .unknown }
        return .multi(badge)
    }

    var accountDisplayName: String {
        account?.displayName ?? "계정 미확인"
    }

    var railIdentifier: String {
        isMultiAccount ? "composer-model-rail-\(provider)-\(accountId)" : "composer-model-rail-\(provider)"
    }

    var railAccessibilityLabel: String {
        displaysAccountName ? "\(providerName) · \(accountDisplayName)" : providerName
    }

    var headerTitle: String {
        displaysAccountName ? "\(providerName) · \(accountDisplayName)" : providerName
    }
}

struct ComposerAccountChipState: Equatable {
    let provider: String?
    let providerName: String?
    let badgeKind: ProviderAccountBadgeKind
    let accountSuffix: String?
    let isUnknown: Bool
    var isHostDefault: Bool = false

    static func isExplicitSessionHostDefault(
        currentProvider: String?,
        currentAccountId: String?,
        directory: ComposerAccountDirectory,
        providers: ProviderDirectory,
        currentHostLoginInUse: Bool
    ) -> Bool {
        let normalizedCurrentProvider = currentProvider.map { providers.key(for: $0) } ?? ""
        guard !normalizedCurrentProvider.isEmpty else { return false }
        let cleanCurrentAccountId = currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return (cleanCurrentAccountId.isEmpty && currentHostLoginInUse)
            || (!cleanCurrentAccountId.isEmpty
                && !directory.isRegisteredAccount(provider: normalizedCurrentProvider, accountId: cleanCurrentAccountId)
                && ComposerAccountDirectory.isExplicitLegacyDefaultAccountId(cleanCurrentAccountId, provider: normalizedCurrentProvider))
    }

    static func resolve(
        selection: ComposerModel?,
        currentProvider: String?,
        currentAccountId: String?,
        directory: ComposerAccountDirectory,
        providers: ProviderDirectory,
        currentHostLoginInUse: Bool = false
    ) -> ComposerAccountChipState {
        let usesSelection = selection.map { !$0.isDefaultReset } ?? false
        let activeProvider: String? = usesSelection ? selection?.provider : currentProvider
        let activeAccountId: String? = usesSelection ? selection?.accountId : currentAccountId
        let cleanCurrentAccountId = currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let normalizedCurrentProvider = currentProvider.map { providers.key(for: $0) } ?? ""
        let normalizedSelectedProvider = selection.map { providers.key(for: $0.provider) } ?? ""
        let activeHostLoginInUse: Bool
        if usesSelection {
            activeHostLoginInUse = normalizedSelectedProvider == normalizedCurrentProvider
                && isExplicitSessionHostDefault(
                    currentProvider: currentProvider,
                    currentAccountId: currentAccountId,
                    directory: directory,
                    providers: providers,
                    currentHostLoginInUse: currentHostLoginInUse
                )
        } else {
            activeHostLoginInUse = currentHostLoginInUse && cleanCurrentAccountId.isEmpty
        }
        return resolve(
            provider: activeProvider,
            accountId: activeAccountId,
            directory: directory,
            providers: providers,
            providerLabel: selection?.providerLabel,
            hostLoginInUse: activeHostLoginInUse,
            allowHostDiscoveryAccount: usesSelection
        )
    }

    static func resolve(
        provider: String?,
        accountId: String?,
        directory: ComposerAccountDirectory,
        providers: ProviderDirectory,
        providerLabel: String? = nil,
        hostLoginInUse: Bool = false,
        allowHostDiscoveryAccount: Bool = false
    ) -> ComposerAccountChipState {
        let trimmedProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanProvider = trimmedProvider.flatMap { $0.isEmpty ? nil : $0 }
        guard let cleanProvider else {
            return ComposerAccountChipState(
                provider: nil,
                providerName: nil,
                badgeKind: .none,
                accountSuffix: nil,
                isUnknown: false
            )
        }
        let providerName = ComposerModelFormatters.providerDisplayName(
            cleanProvider,
            providerLabel: providerLabel,
            providers: providers
        )
        let normalizedProvider = providers.key(for: cleanProvider)
        let cleanAccountId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let isRegisteredSameId = !cleanAccountId.isEmpty
            && directory.isRegisteredAccount(provider: normalizedProvider, accountId: cleanAccountId)
        if allowHostDiscoveryAccount,
           !cleanAccountId.isEmpty,
           !isRegisteredSameId,
           ComposerAccountDirectory.isHostDefaultAccountId(cleanAccountId, provider: normalizedProvider) {
            if !directory.hasLoaded || !directory.hasRegisteredAccount(for: normalizedProvider) {
                return ComposerAccountChipState(
                    provider: cleanProvider,
                    providerName: providerName,
                    badgeKind: .none,
                    accountSuffix: nil,
                    isUnknown: false,
                    isHostDefault: false
                )
            }
            if hostLoginInUse {
                return ComposerAccountChipState(
                    provider: cleanProvider,
                    providerName: providerName,
                    badgeKind: .multi(ComposerAccountDirectory.hostDefaultBadge),
                    accountSuffix: "서버 기본 로그인",
                    isUnknown: false,
                    isHostDefault: true
                )
            }
            return ComposerAccountChipState(
                provider: cleanProvider,
                providerName: providerName,
                badgeKind: .unknown,
                accountSuffix: "계정 미확인",
                isUnknown: true,
                isHostDefault: false
            )
        }
        let isExplicitHostDefault = directory.hasLoaded && (
            (cleanAccountId.isEmpty && hostLoginInUse)
                || (!cleanAccountId.isEmpty
                    && !isRegisteredSameId
                    && ComposerAccountDirectory.isExplicitLegacyDefaultAccountId(cleanAccountId, provider: normalizedProvider))
        )
        switch directory.resolve(provider: normalizedProvider, accountId: accountId, hostLoginInUse: hostLoginInUse) {
        case .single:
            return ComposerAccountChipState(
                provider: cleanProvider,
                providerName: providerName,
                badgeKind: .none,
                accountSuffix: nil,
                isUnknown: false,
                isHostDefault: false
            )
        case .multi(let info):
            return ComposerAccountChipState(
                provider: cleanProvider,
                providerName: providerName,
                badgeKind: .multi(info.badge),
                accountSuffix: info.displayName,
                isUnknown: false,
                isHostDefault: isExplicitHostDefault
            )
        case .unknown:
            return ComposerAccountChipState(
                provider: cleanProvider,
                providerName: providerName,
                badgeKind: .unknown,
                accountSuffix: "계정 미확인",
                isUnknown: true,
                isHostDefault: false
            )
        case .unspecified:
            return ComposerAccountChipState(
                provider: cleanProvider,
                providerName: providerName,
                badgeKind: .none,
                accountSuffix: nil,
                isUnknown: false,
                isHostDefault: false
            )
        }
    }

    func labelText(modelTitle: String) -> String {
        guard let accountSuffix else { return modelTitle }
        let cleaned = ComposerModelFormatters.strippingSegmentPrefix(modelTitle, matching: accountSuffix)
        return "\(cleaned) · \(accountSuffix)"
    }

    func summaryText(modelTitle: String) -> String {
        let modelPart = labelText(modelTitle: modelTitle)
        guard let providerName, !providerName.isEmpty else { return modelPart }
        let cleaned = ComposerModelFormatters.strippingSegmentPrefix(modelPart, matching: providerName)
        return "\(providerName) · \(cleaned)"
    }
}

struct ComposerModelChipLabel: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    @Environment(\.composerAccountDirectory) private var accountDirectory
    let title: String
    var provider: String? = nil
    var accountId: String? = nil
    var currentHostLoginInUse: Bool = false
    var isModelSelection: Bool = false
    let isDisabled: Bool
    var accountDirectoryOverride: ComposerAccountDirectory? = nil

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let ringColor = colorScheme == .dark ? palette.lift : palette.composerColors.surface
        let resolvedDirectory = accountDirectoryOverride ?? accountDirectory
        let trimmedProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanProvider = trimmedProvider.flatMap { $0.isEmpty ? nil : $0 }
        let safeTitle = ComposerModelFormatters.strippingUnsafePrefix(title)
        let shortTitle = ComposerModelFormatters.shortChipTitle(safeTitle, provider: cleanProvider)
        let chipState = ComposerAccountChipState.resolve(
            provider: cleanProvider,
            accountId: accountId,
            directory: resolvedDirectory,
            providers: providers,
            hostLoginInUse: currentHostLoginInUse,
            allowHostDiscoveryAccount: isModelSelection
        )
        let strippedAccountTitle = chipState.accountSuffix.map {
            ComposerModelFormatters.strippingSegmentPrefix(shortTitle, matching: $0)
        } ?? shortTitle
        let baseTitle = (title == "기본 모델") ? "자동" : strippedAccountTitle
        let displayTitle = chipState.labelText(modelTitle: baseTitle)
        HStack(alignment: .center, spacing: AgentFlowSpace.u1_5) {
            if let cleanProvider {
                ProviderAccountIcon(
                    providerId: cleanProvider,
                    displayName: ComposerModelFormatters.providerDisplayName(cleanProvider, providers: providers),
                    size: chipState.badgeKind == .none ? AgentFlowComponentSize.iconSm : AgentFlowComponentSize.iconMd,
                    showTile: false,
                    badgeKind: chipState.badgeKind,
                    ringColor: ringColor
                )
            }
            Text(displayTitle)
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg2)
                .lineLimit(1)
                .minimumScaleFactor(0.85)
                .truncationMode(.tail)
        }
        .padding(.horizontal, AgentFlowSpace.u1_5)
        .frame(minWidth: ComposerLayoutMetrics.buttonTouchTarget, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
        .background(
            GeometryReader { proxy in
                Color.clear.preference(
                    key: ComposerActionFramePreferenceKey.self,
                    value: ["composer-model-chip-box": proxy.frame(in: .global)]
                )
            }
        )
        .opacity(isDisabled ? 0.55 : 1.0)
    }
}

struct ComposerModelControlLabel: View {
    let title: String
    var provider: String? = nil
    var accountId: String? = nil
    var currentHostLoginInUse: Bool = false
    var isModelSelection: Bool = false
    let compact: Bool
    let isDisabled: Bool
    var accountDirectoryOverride: ComposerAccountDirectory? = nil
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    @Environment(\.composerAccountDirectory) private var accountDirectory

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let ringColor = colorScheme == .dark ? palette.lift : palette.composerColors.surface
        let resolvedDirectory = accountDirectoryOverride ?? accountDirectory
        let chipState = ComposerAccountChipState.resolve(
            provider: provider,
            accountId: accountId,
            directory: resolvedDirectory,
            providers: providers,
            hostLoginInUse: currentHostLoginInUse,
            allowHostDiscoveryAccount: isModelSelection
        )
        if compact {
            Group {
                if let cleanProvider = chipState.provider, chipState.badgeKind != .none {
                    ProviderAccountIcon(
                        providerId: cleanProvider,
                        displayName: chipState.providerName ?? cleanProvider,
                        size: AgentFlowComponentSize.iconLg,
                        showTile: false,
                        badgeKind: chipState.badgeKind,
                        ringColor: ringColor
                    )
                } else {
                    Image(systemName: "slider.horizontal.3")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .semibold))
                        .foregroundStyle(palette.fg2)
                }
            }
            .opacity(isDisabled ? 0.55 : 1)
            .frame(
                width: AgentFlowComponentSize.composerCompactButton,
                height: AgentFlowComponentSize.composerCompactButton
            )
            .contentShape(Rectangle())
            .accessibilityLabel(chipState.summaryText(modelTitle: title))
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: ComposerActionFramePreferenceKey.self,
                        value: ["composer-model-chip-box": proxy.frame(in: .global)]
                    )
                }
            )
        } else {
            ComposerModelChipLabel(
                title: title,
                provider: provider,
                accountId: accountId,
                currentHostLoginInUse: currentHostLoginInUse,
                isModelSelection: isModelSelection,
                isDisabled: isDisabled,
                accountDirectoryOverride: resolvedDirectory
            )
            .contentShape(Rectangle())
        }
    }
}

struct ComposerModelPreferenceCache: Equatable {
    private var loadedScope: ProviderDirectoryScope?
    private var loadedPreferences: ModelPreferences = .empty
    private var hasScope = false

    func preferences(for scope: ProviderDirectoryScope?) -> ModelPreferences {
        guard hasScope, loadedScope == scope else { return .empty }
        return loadedPreferences
    }

    mutating func store(_ preferences: ModelPreferences, for scope: ProviderDirectoryScope?) {
        loadedScope = scope
        loadedPreferences = preferences
        hasScope = true
    }

    mutating func clearIfDifferent(from scope: ProviderDirectoryScope?) {
        if hasScope && loadedScope != scope {
            loadedScope = nil
            loadedPreferences = .empty
            hasScope = false
        }
    }
}

enum ComposerModelLoadOutcome: Equatable {
    case ignored
    case success(
        models: [ComposerModel],
        rawDecodedCount: Int,
        omitted: ComposerOmittedModelsInfo?,
        discoveryByProvider: [String: ProviderModelDiscoveryStatus] = [:],
        preferences: ModelPreferences?,
        reconciledSelection: ComposerModel?
    )
    case notFound
    case failure(message: String)
}

struct ComposerModelLoadState: Equatable {
    private(set) var activeScope: ProviderDirectoryScope?
    private(set) var activeTarget: ComposerModelTarget?
    private(set) var models: [ComposerModel]?
    private(set) var rawDecodedCount: Int?
    private(set) var omitted: ComposerOmittedModelsInfo?
    private(set) var discoveryByProvider: [String: ProviderModelDiscoveryStatus] = [:]
    private(set) var error: String?

    mutating func reset() {
        activeScope = nil
        activeTarget = nil
        models = nil
        rawDecodedCount = nil
        omitted = nil
        discoveryByProvider = [:]
        error = nil
    }

    mutating func beginLoad(scope: ProviderDirectoryScope?, target: ComposerModelTarget? = nil) {
        if activeScope != scope || activeTarget != target {
            models = nil
            rawDecodedCount = nil
            omitted = nil
            discoveryByProvider = [:]
        }
        activeScope = scope
        activeTarget = target
        error = nil
    }

    @discardableResult
    mutating func applySuccess(
        scope: ProviderDirectoryScope?,
        target: ComposerModelTarget? = nil,
        models: [ComposerModel],
        rawDecodedCount: Int? = nil,
        omitted: ComposerOmittedModelsInfo? = nil,
        discoveryByProvider: [String: ProviderModelDiscoveryStatus] = [:]
    ) -> Bool {
        guard activeScope == scope, activeTarget == target else { return false }
        self.models = models
        self.rawDecodedCount = rawDecodedCount ?? models.count
        self.omitted = omitted
        self.discoveryByProvider = discoveryByProvider
        self.error = nil
        return true
    }

    @discardableResult
    mutating func applyNotFound(scope: ProviderDirectoryScope?, target: ComposerModelTarget? = nil) -> Bool {
        guard activeScope == scope, activeTarget == target else { return false }
        self.models = []
        self.rawDecodedCount = 0
        self.omitted = nil
        self.discoveryByProvider = [:]
        self.error = nil
        return true
    }

    @discardableResult
    mutating func applyFailure(scope: ProviderDirectoryScope?, target: ComposerModelTarget? = nil, message: String) -> Bool {
        guard activeScope == scope, activeTarget == target else { return false }
        self.error = message
        return true
    }

    @discardableResult
    mutating func apply(_ outcome: ComposerModelLoadOutcome, scope: ProviderDirectoryScope?, target: ComposerModelTarget? = nil) -> Bool {
        switch outcome {
        case .ignored:
            return false
        case .success(let models, let rawDecodedCount, let omitted, let discoveryByProvider, _, _):
            return applySuccess(
                scope: scope,
                target: target,
                models: models,
                rawDecodedCount: rawDecodedCount,
                omitted: omitted,
                discoveryByProvider: discoveryByProvider
            )
        case .notFound:
            return applyNotFound(scope: scope, target: target)
        case .failure(let message):
            return applyFailure(scope: scope, target: target, message: message)
        }
    }
}

private struct ComposerModelTaskKey: Equatable {
    let scope: ProviderDirectoryScope?
    let target: ComposerModelTarget
    let providersRevision: UInt64
    let settingsRevision: UInt64
}

struct ComposerModelPicker: View {
    let repository: any ComposerModelRepository
    let target: ComposerModelTarget
    var currentProvider: String? = nil
    var currentAccountId: String? = nil
    var currentHostLoginInUse: Bool = false
    let currentModel: String?
    var currentServiceTier: String? = nil
    var autonomy: SessionAutonomy? = nil
    @Binding var selection: ComposerModel?
    var compact = false

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.deskRealtimeSignals) private var realtimeSignals
    @Environment(\.providerDirectory) private var providers
    @Environment(\.providerDirectoryScope) private var connectionScope
    @Environment(\.composerAccountDirectory) private var accountDirectory
    @State private var presented = false
    @State private var loadState = ComposerModelLoadState()
    @State private var preferenceCache = ComposerModelPreferenceCache()

    @MainActor
    static func fetchOutcome(
        repository: any ComposerModelRepository,
        scope: ProviderDirectoryScope?,
        target: ComposerModelTarget,
        selection: ComposerModel?,
        currentModel: String?,
        currentProvider: String?,
        currentAccountId: String?,
        cachedPreferences: ModelPreferences,
        isCurrent: () -> Bool
    ) async -> ComposerModelLoadOutcome {
        do {
            async let catalogTask = repository.fetchComposerModelCatalog(for: target)
            async let preferencesTask: ModelPreferences? = {
                do {
                    return try await repository.fetchModelPreferences()
                } catch {
                    return nil
                }
            }()
            let catalog = try await catalogTask
            let loaded = catalog.models
            let fetchedPreferences = await preferencesTask
            guard !Task.isCancelled, isCurrent() else { return .ignored }
            let activePreferences = fetchedPreferences ?? cachedPreferences
            let visible = activePreferences.filteringHiddenModels(
                in: loaded,
                selected: selection,
                currentModel: currentModel,
                currentProvider: currentProvider,
                currentAccountId: currentAccountId
            )
            let reconciled = ComposerModelFormatters.reconcileSelection(selection, catalog: loaded)
            return .success(
                models: visible,
                rawDecodedCount: loaded.count,
                omitted: catalog.omitted,
                discoveryByProvider: catalog.discoveryByProvider,
                preferences: fetchedPreferences,
                reconciledSelection: reconciled
            )
        } catch DomainError.serverRefused(let code, _) where code == "http_404" {
            guard !Task.isCancelled, isCurrent() else { return .ignored }
            return .notFound
        } catch {
            guard !Task.isCancelled, isCurrent() else { return .ignored }
            return .failure(message: UserFacingCopy.errorMessageKo(error))
        }
    }

    var body: some View {
        let effectiveDirectory = accountDirectory.mergingHostDefaults(
            from: loadState.models ?? [],
            providers: providers
        )
        let chipTitle = ComposerModelFormatters.chipTitle(
            selection: selection,
            current: currentModel,
            currentServiceTier: currentServiceTier,
            accountDirectory: effectiveDirectory,
            providers: providers
        )
        let chipProvider = [selection?.provider, currentProvider]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty }
        let usesSelection = selection.map { !$0.isDefaultReset } ?? false
        let chipAccountId = selection.flatMap { $0.isDefaultReset ? nil : $0.accountId } ?? currentAccountId
        let chipHostLoginInUse: Bool = {
            if usesSelection {
                let selectedProvider = selection.map { providers.key(for: $0.provider) } ?? ""
                let sessionProvider = currentProvider.map { providers.key(for: $0) } ?? ""
                return selectedProvider == sessionProvider
                    && ComposerAccountChipState.isExplicitSessionHostDefault(
                        currentProvider: currentProvider,
                        currentAccountId: currentAccountId,
                        directory: effectiveDirectory,
                        providers: providers,
                        currentHostLoginInUse: currentHostLoginInUse
                    )
            }
            return currentHostLoginInUse
                && (currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty != false)
        }()
        let chipState = ComposerAccountChipState.resolve(
            selection: selection,
            currentProvider: currentProvider,
            currentAccountId: currentAccountId,
            directory: effectiveDirectory,
            providers: providers,
            currentHostLoginInUse: currentHostLoginInUse
        )
        let accessibilitySummary = chipState.summaryText(modelTitle: chipTitle)
        Button {
            loadState.reset()
            presented = true
        } label: {
            ComposerModelControlLabel(
                title: chipTitle,
                provider: chipProvider,
                accountId: chipAccountId,
                currentHostLoginInUse: chipHostLoginInUse,
                isModelSelection: usesSelection,
                compact: compact,
                isDisabled: !isEnabled,
                accountDirectoryOverride: effectiveDirectory
            )
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel(chipState.badgeKind == .none ? "대화 모델" : "모델과 계정 선택")
        .accessibilityValue(accessibilitySummary)
        .accessibilityHint(selection?.efforts.isEmpty == false ? "모델과 생각하는 정도를 고릅니다" : "모델과 계정을 고릅니다")
        .accessibilityIdentifier("composer-model-chip")
        .sheet(isPresented: $presented) {
            ComposerModelSheet(
                target: target,
                currentProvider: currentProvider,
                currentAccountId: currentAccountId,
                currentHostLoginInUse: currentHostLoginInUse,
                currentModel: currentModel,
                currentServiceTier: currentServiceTier,
                autonomy: autonomy,
                selection: $selection,
                models: loadState.models,
                rawDecodedModelCount: loadState.rawDecodedCount,
                omittedModels: loadState.omitted,
                discoveryByProvider: loadState.discoveryByProvider,
                error: loadState.error,
                accountDirectory: effectiveDirectory,
                onClose: { presented = false }
            )
            .presentationDetents([.height(560), .large])
            .presentationCornerRadius(AgentFlowRadius.xl)
            .presentationDragIndicator(.hidden)
            .presentationContentInteraction(.scrolls)
            .task(
                id: ComposerModelTaskKey(
                    scope: connectionScope,
                    target: target,
                    providersRevision: realtimeSignals.providersRevision,
                    settingsRevision: realtimeSignals.settingsRevision
                )
            ) {
                let requestScope = connectionScope
                let requestTarget = target
                preferenceCache.clearIfDifferent(from: requestScope)
                loadState.beginLoad(scope: requestScope, target: requestTarget)
                let outcome = await Self.fetchOutcome(
                    repository: repository,
                    scope: requestScope,
                    target: requestTarget,
                    selection: selection,
                    currentModel: currentModel,
                    currentProvider: currentProvider,
                    currentAccountId: currentAccountId,
                    cachedPreferences: preferenceCache.preferences(for: requestScope),
                    isCurrent: { connectionScope == requestScope && target == requestTarget }
                )
                guard loadState.apply(outcome, scope: requestScope, target: requestTarget) else { return }
                if case .success(_, _, _, _, let fetchedPreferences, let reconciled) = outcome {
                    if let fetchedPreferences {
                        preferenceCache.store(fetchedPreferences, for: requestScope)
                    }
                    if let reconciled {
                        selection = reconciled
                    }
                }
            }
        }
    }
}

enum ComposerModelFavorites {
    static let storageKey = "composer.favoriteModels"

    static func key(for model: ComposerModel) -> String {
        "\(model.accountId)\t\(model.model)"
    }

    static func keys(in raw: String) -> Set<String> {
        Set(raw.split(separator: "\n").map(String.init))
    }

    static func toggling(_ model: ComposerModel, in raw: String) -> String {
        keys(in: raw).symmetricDifference([key(for: model)]).sorted().joined(separator: "\n")
    }
}

enum ComposerModelRailTab: Hashable {
    case favorites
    case provider(String)
    case account(provider: String, accountId: String)

    static func initial(selected: String?, current: String?, available: [String], providers: ProviderDirectory) -> ComposerModelRailTab? {
        let preferred = [selected, current].compactMap { $0 }.map { providers.key(for: $0) }
        let match = preferred.lazy.compactMap { key in
            available.first { providers.key(for: $0) == key }
        }.first
        return (match ?? available.first).map { .provider($0) }
    }

    static func initialAccountTab(
        selectedProvider: String?,
        selectedAccountId: String?,
        currentProvider: String?,
        currentAccountId: String?,
        isCurrentUnknown: Bool,
        groups: [ComposerAccountModelGroup],
        providers: ProviderDirectory,
        isCurrentHostDefaultMulti: Bool = false
    ) -> ComposerModelRailTab? {
        if let selectedProvider, let selectedAccountId,
           let matched = groups.first(where: {
               providers.key(for: $0.provider) == providers.key(for: selectedProvider)
                   && $0.accountId == selectedAccountId
           }) {
            return .account(provider: matched.provider, accountId: matched.accountId)
        }
        if isCurrentUnknown || isCurrentHostDefaultMulti {
            return nil
        }
        if let currentProvider, let currentAccountId, !currentAccountId.isEmpty,
           let matched = groups.first(where: {
               providers.key(for: $0.provider) == providers.key(for: currentProvider)
                   && $0.accountId == currentAccountId
           }) {
            return .account(provider: matched.provider, accountId: matched.accountId)
        }
        if let currentProvider {
            let matching = groups.filter { providers.key(for: $0.provider) == providers.key(for: currentProvider) }
            if matching.count == 1, let only = matching.first {
                return .account(provider: only.provider, accountId: only.accountId)
            }
        }
        return groups.first.map { .account(provider: $0.provider, accountId: $0.accountId) }
    }
}

struct ComposerPermissionDisplay: Equatable {
    static let phoneNotice = "휴대폰에서는 실행 권한을 보기만 할 수 있어요."

    let value: String
    let detail: String

    static func resolve(autonomy: SessionAutonomy?, scope: MobileScope?, blockedReason: String? = nil) -> ComposerPermissionDisplay {
        let requested = autonomy?.requested.flatMap { $0.isEmpty ? nil : $0 }
        let effective = autonomy?.effective.flatMap { $0.isEmpty ? nil : $0 }
        let level = effective ?? requested
        let value = level.map(SessionAutonomy.label) ?? "확인할 수 없음"
        let scopeLine: String? = scope.map {
            switch $0 {
            case .standard: "연결 범위: 표준"
            case .readonly: "연결 범위: 읽기 전용"
            }
        }
        let capped = effective != nil && requested != nil && requested != effective
        let detail = [
            level.flatMap(UserFacingCopy.sessionAutonomyDescriptionKo),
            capped ? requested.map { "설정한 권한은 \(SessionAutonomy.label($0))이지만 상한이 적용됐어요." } : nil,
            scopeLine,
            blockedReason ?? phoneNotice
        ].compactMap { $0 }.joined(separator: "\n")
        return ComposerPermissionDisplay(value: value, detail: detail)
    }
}

struct ComposerModelSheet: View {
    static let pinnedOptionsMinHeight: CGFloat = 520

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.providerDirectory) private var providers
    @Environment(\.composerUsageSource) private var usageSource
    @AppStorage(ComposerModelFavorites.storageKey) private var storedFavorites = ""
    @State private var pickedTab: ComposerModelRailTab?
    @State private var query = ""
    @State private var showsPermissionDetail = false
    @State private var showsSpeedOptions = false
    @State private var draftSelection: ComposerModel?
    let target: ComposerModelTarget
    let currentProvider: String?
    var currentAccountId: String? = nil
    var currentHostLoginInUse: Bool = false
    let currentModel: String?
    var currentServiceTier: String? = nil
    let autonomy: SessionAutonomy?
    @Binding var selection: ComposerModel?
    let models: [ComposerModel]?
    var rawDecodedModelCount: Int? = nil
    var omittedModels: ComposerOmittedModelsInfo? = nil
    var discoveryByProvider: [String: ProviderModelDiscoveryStatus] = [:]
    let error: String?
    var accountDirectory: ComposerAccountDirectory = .unloaded
    let onClose: () -> Void

    init(
        target: ComposerModelTarget,
        currentProvider: String?,
        currentAccountId: String? = nil,
        currentHostLoginInUse: Bool = false,
        currentModel: String?,
        currentServiceTier: String? = nil,
        autonomy: SessionAutonomy?,
        selection: Binding<ComposerModel?>,
        models: [ComposerModel]?,
        rawDecodedModelCount: Int? = nil,
        omittedModels: ComposerOmittedModelsInfo? = nil,
        discoveryByProvider: [String: ProviderModelDiscoveryStatus] = [:],
        error: String?,
        accountDirectory: ComposerAccountDirectory = .unloaded,
        initialTab: ComposerModelRailTab? = nil,
        onClose: @escaping () -> Void
    ) {
        self.target = target
        self.currentProvider = currentProvider
        self.currentAccountId = currentAccountId
        self.currentHostLoginInUse = currentHostLoginInUse
        self.currentModel = currentModel
        self.currentServiceTier = currentServiceTier
        self.autonomy = autonomy
        self._selection = selection
        self.models = models
        self.rawDecodedModelCount = rawDecodedModelCount
        self.omittedModels = omittedModels
        self.discoveryByProvider = discoveryByProvider
        self.error = error
        self.accountDirectory = accountDirectory
        self.onClose = onClose
        self._draftSelection = State(initialValue: selection.wrappedValue)
        self._pickedTab = State(initialValue: initialTab)
    }

    static func isAllModelsDropped(
        models: [ComposerModel]?,
        rawDecodedModelCount: Int? = nil,
        omittedModels: ComposerOmittedModelsInfo?
    ) -> Bool {
        guard (omittedModels?.count ?? 0) > 0 else { return false }
        if let rawDecodedModelCount {
            return rawDecodedModelCount == 0
        }
        return models?.isEmpty == true
    }

    static func resolvedTab(
        pickedTab: ComposerModelRailTab?,
        homeTab: ComposerModelRailTab?,
        groups: [ComposerAccountModelGroup],
        allModelsDropped: Bool
    ) -> ComposerModelRailTab? {
        if allModelsDropped {
            return nil
        }
        guard let pickedTab else { return homeTab }
        switch pickedTab {
        case .favorites:
            return .favorites
        case .provider(let provider):
            return groups.contains(where: { $0.provider == provider }) ? pickedTab : homeTab
        case .account(let provider, let accountId):
            return groups.contains(where: { $0.provider == provider && $0.accountId == accountId }) ? pickedTab : homeTab
        }
    }

    static func resolvedDroppedNotice(
        models: [ComposerModel]?,
        rawDecodedModelCount: Int? = nil,
        omittedModels: ComposerOmittedModelsInfo?,
        tab: ComposerModelRailTab?,
        groups: [ComposerAccountModelGroup],
        searchText: String,
        providers: ProviderDirectory
    ) -> String? {
        guard let omittedModels, omittedModels.count > 0 else { return nil }
        let allDropped = isAllModelsDropped(
            models: models,
            rawDecodedModelCount: rawDecodedModelCount,
            omittedModels: omittedModels
        )
        if allDropped {
            return omittedModels.noticeTextKo(allModelsDropped: true)
        }
        if !searchText.isEmpty {
            return omittedModels.noticeTextKo(forProvider: nil, providers: providers)
        }
        let visibleProviders = Set(groups.map { providers.key(for: $0.provider) })
        switch tab {
        case .provider(let provider), .account(let provider, _):
            return omittedModels.noticeTextKo(
                forProvider: provider,
                visibleProviders: visibleProviders,
                providers: providers
            )
        case .favorites, nil:
            return omittedModels.noticeTextKo(forProvider: nil, providers: providers)
        }
    }

    static func resolvedDiscoveryNotice(
        discoveryByProvider: [String: ProviderModelDiscoveryStatus],
        providers: ProviderDirectory,
        tab: ComposerModelRailTab?,
        searchText: String
    ) -> (message: String, isWarning: Bool)? {
        var merged: [String: ProviderModelDiscoveryStatus] = [:]
        for entry in providers.entries {
            if let status = entry.discovery, status.hasNotice {
                merged[providers.key(for: entry.id.wire)] = status
            }
        }
        for (rawProvider, status) in discoveryByProvider where status.hasNotice {
            merged[providers.key(for: rawProvider)] = status
        }
        guard !merged.isEmpty else { return nil }
        let targetKeys: [String]
        if searchText.isEmpty {
            switch tab {
            case .provider(let provider), .account(let provider, _):
                let key = providers.key(for: provider)
                targetKeys = merged[key] != nil ? [key] : []
            case .favorites, nil:
                targetKeys = merged.keys.sorted { providers.order(of: $0) < providers.order(of: $1) }
            }
        } else {
            targetKeys = merged.keys.sorted { providers.order(of: $0) < providers.order(of: $1) }
        }
        var lines: [String] = []
        var hasWarning = false
        for key in targetKeys {
            guard let status = merged[key],
                  let line = status.noticeSummaryKo(providerName: targetKeys.count > 1 ? providers.name(for: key) : nil) else {
                continue
            }
            if !lines.contains(line) {
                lines.append(line)
            }
            if status.failureKind != nil {
                hasWarning = true
            }
        }
        guard !lines.isEmpty else { return nil }
        return (lines.joined(separator: "\n"), hasWarning)
    }

    private var searchText: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var modelOptionAccountId: String? {
        guard accountDirectory.hasLoaded, let currentProvider, let currentAccountId else {
            return currentAccountId
        }
        let provider = providers.key(for: currentProvider)
        let hostId = "host:\(provider)"
        guard ComposerAccountDirectory.isExplicitLegacyDefaultAccountId(currentAccountId, provider: provider),
              !accountDirectory.isRegisteredAccount(provider: provider, accountId: currentAccountId),
              !accountDirectory.isRegisteredAccount(provider: provider, accountId: hostId) else {
            return currentAccountId
        }
        return hostId
    }

    private var isDirty: Bool {
        draftSelection != selection
    }

    private func isValidDraft(_ directory: ComposerAccountDirectory) -> Bool {
        guard let draftSelection, !draftSelection.isDefaultReset else {
            let cleanAccountId = currentAccountId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return cleanAccountId.isEmpty || !resolvedDraftState(directory).isUnknown
        }
        if let models, !models.contains(where: { ComposerModelFormatters.matchesModel(draftSelection, $0) }) {
            return false
        }
        let normalizedProvider = providers.key(for: draftSelection.provider)
        if !directory.isRegisteredAccount(provider: normalizedProvider, accountId: draftSelection.accountId),
           ComposerAccountDirectory.isHostDefaultAccountId(draftSelection.accountId, provider: normalizedProvider) {
            if !directory.hasLoaded || !directory.hasRegisteredAccount(for: normalizedProvider) {
                return true
            }
            let normalizedCurrentProvider = currentProvider.map { providers.key(for: $0) } ?? ""
            return normalizedProvider == normalizedCurrentProvider
                && ComposerAccountChipState.isExplicitSessionHostDefault(
                    currentProvider: currentProvider,
                    currentAccountId: currentAccountId,
                    directory: directory,
                    providers: providers,
                    currentHostLoginInUse: currentHostLoginInUse
                )
        }
        return directory.resolve(provider: normalizedProvider, accountId: draftSelection.accountId) != .unknown
    }

    private func resolvedActiveState(_ directory: ComposerAccountDirectory) -> ComposerAccountChipState {
        ComposerAccountChipState.resolve(
            selection: selection,
            currentProvider: currentProvider,
            currentAccountId: currentAccountId,
            directory: directory,
            providers: providers,
            currentHostLoginInUse: currentHostLoginInUse
        )
    }

    private func resolvedDraftState(_ directory: ComposerAccountDirectory) -> ComposerAccountChipState {
        ComposerAccountChipState.resolve(
            selection: draftSelection,
            currentProvider: currentProvider,
            currentAccountId: currentAccountId,
            directory: directory,
            providers: providers,
            currentHostLoginInUse: currentHostLoginInUse
        )
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let activeDirectory = accountDirectory.mergingHostDefaults(from: models ?? [], providers: providers)
        let activeState = resolvedActiveState(activeDirectory)
        let draftState = resolvedDraftState(activeDirectory)
        let normalizedCurrentProvider = currentProvider.map { providers.key(for: $0) } ?? ""
        let isCurrentExplicitHostDefault = ComposerAccountChipState.isExplicitSessionHostDefault(
            currentProvider: currentProvider,
            currentAccountId: currentAccountId,
            directory: activeDirectory,
            providers: providers,
            currentHostLoginInUse: currentHostLoginInUse
        )
        let hostDefaultRegisteredProviders: Set<String> = (activeDirectory.hasLoaded && isCurrentExplicitHostDefault && activeDirectory.hasRegisteredAccount(for: normalizedCurrentProvider))
            ? [normalizedCurrentProvider]
            : []
        let groups = ComposerModelFormatters.groupedByAccount(
            models ?? [],
            directory: activeDirectory,
            providers: providers,
            accountIdentityProviders: hostDefaultRegisteredProviders
        )
        let homeTab = ComposerModelRailTab.initialAccountTab(
            selectedProvider: draftSelection?.provider,
            selectedAccountId: draftSelection?.accountId,
            currentProvider: currentProvider,
            currentAccountId: currentAccountId,
            isCurrentUnknown: activeState.isUnknown,
            groups: groups,
            providers: providers,
            isCurrentHostDefaultMulti: (activeState.isHostDefault && activeState.badgeKind != .none)
                || (!activeDirectory.hasLoaded && isCurrentExplicitHostDefault)
        )
        let allModelsDropped = Self.isAllModelsDropped(
            models: models,
            rawDecodedModelCount: rawDecodedModelCount,
            omittedModels: omittedModels
        )
        let tab = Self.resolvedTab(
            pickedTab: pickedTab,
            homeTab: homeTab,
            groups: groups,
            allModelsDropped: allModelsDropped
        )
        let hasMultiAccount = groups.contains { $0.isMultiAccount || $0.showAccountIdentity } || activeDirectory.hasAnyMultiAccount
        let canApply = isDirty && isValidDraft(activeDirectory)
        let activeTitle = ComposerModelFormatters.chipTitle(
            selection: selection,
            current: currentModel,
            currentServiceTier: currentServiceTier,
            accountDirectory: activeDirectory,
            providers: providers
        )
        let draftTitle = ComposerModelFormatters.chipTitle(
            selection: draftSelection,
            current: currentModel,
            currentServiceTier: currentServiceTier,
            accountDirectory: activeDirectory,
            providers: providers
        )
        let showUnknownNotice = activeState.isUnknown && draftState.isUnknown
        let showHostDefaultNotice = activeState.isHostDefault && activeState.badgeKind != .none && draftState.isHostDefault

        GeometryReader { proxy in
            let pinsOptions = proxy.size.height >= Self.pinnedOptionsMinHeight && !dynamicTypeSize.isAccessibilitySize
            VStack(spacing: AgentFlowSpace.u2) {
                Capsule(style: .continuous)
                    .fill(palette.line2)
                    .frame(width: AgentFlowSpace.u9, height: AgentFlowSpace.u1)
                    .padding(.top, AgentFlowSpace.u2)
                    .accessibilityHidden(true)
                searchBar(palette)
                currentSummaryStrip(
                    activeState: activeState,
                    activeTitle: activeTitle,
                    palette: palette
                )
                HStack(alignment: .top, spacing: 0) {
                    rail(groups: groups, tab: tab, hasMultiAccount: hasMultiAccount, palette: palette)
                    Rectangle()
                        .fill(palette.line)
                        .frame(width: AgentFlowBorder.hairline)
                        .accessibilityHidden(true)
                    ScrollView {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            if showHostDefaultNotice {
                                hostDefaultNoticeBanner(palette)
                            }
                            if showUnknownNotice {
                                unknownNoticeBanner(palette)
                            }
                            modelList(
                                groups: groups,
                                tab: tab,
                                directory: activeDirectory,
                                isHostDefault: activeState.isHostDefault && activeState.badgeKind != .none,
                                palette: palette
                            )
                            if !pinsOptions { optionsCard(palette) }
                        }
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.bottom, AgentFlowSpace.u3)
                    }
                    .scrollBounceBehavior(.basedOnSize)
                }
                if pinsOptions {
                    optionsCard(palette)
                        .padding(.horizontal, AgentFlowSpace.u2)
                }
                if canApply {
                    let pendingSummary: String = {
                        let base = draftState.summaryText(modelTitle: draftTitle)
                        guard draftState.accountSuffix == nil,
                              let draftSelection, !draftSelection.isDefaultReset,
                              hostDefaultRegisteredProviders.contains(providers.key(for: draftSelection.provider)),
                              let acct = activeDirectory.account(provider: draftSelection.provider, accountId: draftSelection.accountId) else {
                            return base
                        }
                        return "\(base) · \(acct.displayName)"
                    }()
                    Text("적용할 선택 · \(pendingSummary)")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .accessibilityIdentifier("composer-model-pending")
                }
                footer(canApply: canApply)
            }
            .padding(.bottom, AgentFlowSpace.u3)
        }
        .background(palette.sheetBg.ignoresSafeArea())
        .onChange(of: selection) { oldValue, newValue in
            if draftSelection == oldValue {
                draftSelection = newValue
            }
        }
    }

    private func currentSummaryStrip(
        activeState: ComposerAccountChipState,
        activeTitle: String,
        palette: AgentFlowPalette
    ) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            Text("사용 중")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .fixedSize()
            if let provider = activeState.provider {
                ProviderAccountIcon(
                    providerId: provider,
                    displayName: activeState.providerName ?? provider,
                    size: AgentFlowComponentSize.iconMd,
                    showTile: false,
                    badgeKind: activeState.badgeKind,
                    ringColor: palette.sheetBg
                )
            }
            Text(activeState.summaryText(modelTitle: activeTitle))
                .font(AgentFlowFont.xxs)
                .foregroundStyle(activeState.isUnknown ? palette.amb : palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u1)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("composer-model-current-summary")
    }

    private func hostDefaultNoticeBanner(_ palette: AgentFlowPalette) -> some View {
        Text("서버 기본 로그인으로 대화 중이에요. 프로젝트 기본 계정과는 별개예요.")
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.fg2)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(AgentFlowSpace.u2_5)
            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s2))
            .accessibilityIdentifier("composer-account-host-notice")
    }

    private func unknownNoticeBanner(_ palette: AgentFlowPalette) -> some View {
        Text("계정을 확인할 수 없어요. 사용할 계정을 골라 주세요.")
            .font(AgentFlowFont.xxs)
            .foregroundStyle(palette.amb)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(AgentFlowSpace.u2_5)
            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.ambs))
            .accessibilityIdentifier("composer-account-unknown-notice")
    }

    private func footer(canApply: Bool) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            Button("취소", action: onClose)
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .frame(maxWidth: .infinity, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
                .keyboardShortcut(.cancelAction)
                .accessibilityIdentifier("composer-model-cancel")
            Button("적용") {
                selection = draftSelection
                onClose()
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .frame(maxWidth: .infinity, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
            .disabled(!canApply)
            .accessibilityIdentifier("composer-model-apply")
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.top, AgentFlowSpace.u1)
    }

    private func searchBar(_ palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Button(action: onClose) {
                Image(systemName: "chevron.backward")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .foregroundStyle(palette.fg)
                    .frame(width: ComposerLayoutMetrics.buttonTouchTarget, height: ComposerLayoutMetrics.buttonTouchTarget)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(NaraCopy.backAction)
            .accessibilityIdentifier("composer-model-back")
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(palette.fg3)
                    .accessibilityHidden(true)
                TextField("모델 찾기", text: $query)
                    .textFieldStyle(.plain)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("composer-model-search")
            }
            .padding(.horizontal, AgentFlowSpace.u3_5)
            .frame(minHeight: ComposerLayoutMetrics.buttonTouchTarget)
            .background(Capsule(style: .continuous).fill(palette.sunk))
        }
        .padding(.horizontal, AgentFlowSpace.u2)
    }

    private func rail(
        groups: [ComposerAccountModelGroup],
        tab: ComposerModelRailTab?,
        hasMultiAccount: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let railWidth: CGFloat = hasMultiAccount ? (dynamicTypeSize.isAccessibilitySize ? 104 : 84) : 60
        return ScrollView(showsIndicators: false) {
            VStack(spacing: AgentFlowSpace.u1) {
                railButton(
                    .favorites,
                    isSelected: tab == .favorites,
                    label: "즐겨찾기",
                    caption: nil,
                    palette: palette
                ) {
                    Image(systemName: tab == .favorites ? "star.fill" : "star")
                        .font(.system(size: AgentFlowComponentSize.iconLg))
                }
                .accessibilityIdentifier("composer-model-favorites")
                ForEach(groups) { group in
                    let tabKey = ComposerModelRailTab.account(provider: group.provider, accountId: group.accountId)
                    let isSelected = tab == tabKey || tab == .provider(group.provider)
                    railButton(
                        tabKey,
                        isSelected: isSelected,
                        label: group.railAccessibilityLabel,
                        caption: group.displaysAccountName ? group.accountDisplayName : nil,
                        palette: palette
                    ) {
                        ProviderAccountIcon(
                            providerId: group.provider,
                            displayName: group.providerName,
                            size: AgentFlowComponentSize.iconLg,
                            showTile: false,
                            badgeKind: group.badgeKind,
                            ringColor: palette.sheetBg
                        )
                    }
                    .accessibilityIdentifier(group.railIdentifier)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u1_5)
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(width: railWidth)
    }

    private func railButton<Icon: View>(
        _ tab: ComposerModelRailTab,
        isSelected: Bool,
        label: String,
        caption: String?,
        palette: AgentFlowPalette,
        @ViewBuilder icon: () -> Icon
    ) -> some View {
        let highlighted = isSelected && searchText.isEmpty
        return Button {
            query = ""
            pickedTab = tab
        } label: {
            VStack(spacing: AgentFlowSpace.u1) {
                icon()
                    .foregroundStyle(highlighted ? palette.fg : palette.fg3)
                if let caption, !caption.isEmpty {
                    Text(caption)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(highlighted ? palette.fg : palette.fg2)
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                        .lineLimit(3)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u1)
            .padding(.vertical, AgentFlowSpace.u1_5)
            .frame(maxWidth: .infinity, minHeight: ComposerLayoutMetrics.buttonTouchTarget)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(highlighted ? palette.sel : Color.clear)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityAddTraits(highlighted ? .isSelected : [])
    }

    @ViewBuilder
    private func modelList(
        groups: [ComposerAccountModelGroup],
        tab: ComposerModelRailTab?,
        directory: ComposerAccountDirectory,
        isHostDefault: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let shown = ComposerModelFormatters.visibleAccountGroups(
            groups,
            tab: tab,
            query: searchText,
            favorites: ComposerModelFavorites.keys(in: storedFavorites),
            directory: directory
        )
        let allModelsDropped = Self.isAllModelsDropped(
            models: models,
            rawDecodedModelCount: rawDecodedModelCount,
            omittedModels: omittedModels
        )
        let droppedNotice = Self.resolvedDroppedNotice(
            models: models,
            rawDecodedModelCount: rawDecodedModelCount,
            omittedModels: omittedModels,
            tab: tab,
            groups: groups,
            searchText: searchText,
            providers: providers
        )
        let showAccountBadgeOnRow = tab == .favorites || !searchText.isEmpty
        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
            if let error {
                RefusalNoticeBanner(title: "모델 목록을 불러오지 못했습니다", detail: error)
            }
            if models == nil {
                if error == nil {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, AgentFlowSpace.u5)
                }
            } else if allModelsDropped {
                if !searchText.isEmpty {
                    Text(emptyMessage(tab: tab))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(AgentFlowSpace.u3)
                        .accessibilityIdentifier("composer-model-empty")
                }
            } else if shown.isEmpty {
                if tab == nil {
                    EmptyView()
                } else if searchText.isEmpty, tab != .favorites {
                    defaultRow(palette, isHostDefault: isHostDefault)
                } else {
                    Text(emptyMessage(tab: tab))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(AgentFlowSpace.u3)
                        .accessibilityIdentifier("composer-model-empty")
                }
            }
            if let droppedNotice {
                NaraNote(
                    message: droppedNotice,
                    tone: .neutral
                )
                .accessibilityIdentifier("model-picker-dropped-models-notice")
            }
            if let discoveryNotice = Self.resolvedDiscoveryNotice(
                discoveryByProvider: discoveryByProvider,
                providers: providers,
                tab: tab,
                searchText: searchText
            ) {
                NaraNote(
                    message: discoveryNotice.message,
                    tone: discoveryNotice.isWarning ? .warning : .neutral
                )
                .accessibilityIdentifier("model-picker-discovery-notice")
            }
            ForEach(Array(shown.enumerated()), id: \.element.id) { index, group in
                let dedupedModels = group.models.filter { model in
                    guard searchText.isEmpty, tab != .favorites else {
                        return true
                    }
                    return !ComposerModelFormatters.isCatalogDefaultDuplicate(model, provider: group.provider, providerName: group.providerName)
                }
                HStack(spacing: AgentFlowSpace.u1_5) {
                    ProviderAccountIcon(
                        providerId: group.provider,
                        displayName: group.providerName,
                        size: AgentFlowComponentSize.iconSm,
                        showTile: false,
                        badgeKind: group.badgeKind,
                        ringColor: palette.sheetBg
                    )
                    Text(group.headerTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                }
                .padding(.horizontal, AgentFlowSpace.u2)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowSpace.u1)
                if index == 0, searchText.isEmpty, tab != .favorites {
                    defaultRow(palette, isHostDefault: isHostDefault)
                }
                ForEach(dedupedModels, id: \.self) {
                    modelRow($0, group: group, directory: directory, showAccountSubtitle: showAccountBadgeOnRow && group.displaysAccountName, palette: palette)
                }
                if searchText.isEmpty, tab != .favorites, let quota = group.account?.quotaSummary, !quota.isEmpty {
                    Text(quota)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.top, AgentFlowSpace.u1)
                        .accessibilityIdentifier("composer-model-account-quota")
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func emptyMessage(tab: ComposerModelRailTab?) -> String {
        if !searchText.isEmpty { return "찾는 모델이 없어요." }
        if tab == .favorites { return "별을 누른 모델이 여기에 모여요." }
        return "호스트에 사용 가능한 구독 모델이 없습니다."
    }

    private func defaultRow(_ palette: AgentFlowPalette, isHostDefault: Bool) -> some View {
        let isSelected = (draftSelection == nil && !isHostDefault) || draftSelection?.isDefaultReset == true
        return radioButton(
            title: "자동",
            subtitle: "일에 맞춰 골라요",
            badge: "기본",
            isSelected: isSelected,
            palette: palette
        ) {
            draftSelection = ComposerModelFormatters.defaultOptionSelection(target: target, currentProvider: currentProvider)
        }
        .accessibilityLabel(ComposerModelFormatters.defaultOptionSubtitle(currentModel: currentModel))
        .accessibilityIdentifier("composer-model-default")
        .background(rowShape.fill(isSelected ? palette.sel : Color.clear))
    }

    private func modelRow(
        _ model: ComposerModel,
        group: ComposerAccountModelGroup,
        directory: ComposerAccountDirectory,
        showAccountSubtitle: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let isSelected = ComposerModelFormatters.matchesModel(draftSelection, model)
        let isFavorite = ComposerModelFavorites.keys(in: storedFavorites).contains(ComposerModelFavorites.key(for: model))
        let displayLabel = ComposerModelFormatters.displayModelTitle(
            model,
            provider: group.provider,
            providerName: group.providerName,
            accountName: group.displaysAccountName ? group.accountDisplayName : nil,
            rawAccountLabel: directory.rawLabel(provider: group.provider, accountId: group.accountId)
        )
        let rowSubtitle = showAccountSubtitle ? group.accountDisplayName : nil
        let rowIdentifier = group.isMultiAccount
            ? "composer-model-row-\(model.accountId)-\(model.model)"
            : "composer-model-row-\(model.model)"
        let starIdentifier = group.isMultiAccount
            ? "composer-model-star-\(model.accountId)-\(model.model)"
            : "composer-model-star-\(model.model)"
        return HStack(spacing: 0) {
            radioButton(title: displayLabel, subtitle: rowSubtitle, badge: nil, isSelected: isSelected, palette: palette) {
                draftSelection = ComposerModelFormatters.resolvedSelection(
                    option: model,
                    current: draftSelection,
                    currentProvider: currentProvider,
                    currentAccountId: modelOptionAccountId,
                    currentModel: currentModel,
                    currentServiceTier: currentServiceTier,
                    models: models,
                    currentHostLoginInUse: currentHostLoginInUse
                )
            }
            .accessibilityIdentifier(rowIdentifier)
            Button {
                storedFavorites = ComposerModelFavorites.toggling(model, in: storedFavorites)
            } label: {
                Image(systemName: isFavorite ? "star.fill" : "star")
                    .font(.system(size: AgentFlowComponentSize.iconMd))
                    .foregroundStyle(isFavorite ? palette.fg : palette.fg3)
                    .frame(width: AgentFlowComponentSize.controlLg, height: AgentFlowComponentSize.controlLg)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(isFavorite ? "\(displayLabel) 즐겨찾기 해제" : "\(displayLabel) 즐겨찾기")
            .accessibilityIdentifier(starIdentifier)
        }
        .background(rowShape.fill(isSelected ? palette.sel : Color.clear))
    }

    private var rowShape: RoundedRectangle {
        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
    }

    private func radioButton(
        title: String,
        subtitle: String?,
        badge: String?,
        isSelected: Bool,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: AgentFlowSpace.u3) {
                NaraRadioMark(isSelected: isSelected)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Text(title)
                            .font(.system(size: AgentFlowLegacySpace.v15, weight: .medium))
                            .foregroundStyle(palette.fg)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .layoutPriority(1)
                        if let badge {
                            Text(badge)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                                .padding(.horizontal, AgentFlowSpace.u1_5)
                                .padding(.vertical, AgentFlowSpace.u0_5)
                                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s3))
                                .fixedSize()
                        }
                    }
                    if let subtitle, !subtitle.isEmpty {
                        Text(subtitle)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .padding(.vertical, AgentFlowSpace.u1_5)
            .frame(maxWidth: .infinity, minHeight: subtitle == nil ? AgentFlowComponentSize.controlLg : 52, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func optionsCard(_ palette: AgentFlowPalette) -> some View {
        let active = ComposerModelFormatters.activeModelWithEfforts(selection: draftSelection, models: models)
        let speedModel = ComposerModelFormatters.activeModelWithServiceTiers(
            selection: draftSelection,
            currentProvider: currentProvider,
            currentAccountId: modelOptionAccountId,
            currentModel: currentModel,
            currentServiceTier: currentServiceTier,
            models: models,
            currentHostLoginInUse: currentHostLoginInUse
        )
        let hasPickedModel = draftSelection != nil && draftSelection?.isDefaultReset != true
        let effortDisabledReason: String? = {
            guard active == nil else { return nil }
            return hasPickedModel ? "이 모델은 추론 강도를 지원하지 않아요" : "모델을 고르면 바꿀 수 있어요"
        }()
        let permission = ComposerPermissionDisplay.resolve(
            autonomy: autonomy,
            scope: usageSource?.profile.scope,
            blockedReason: usageSource?.mutationDisabledReason
        )
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("옵션")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .padding(.horizontal, AgentFlowSpace.u3)
                .accessibilityAddTraits(.isHeader)
            VStack(alignment: .leading, spacing: 0) {
                Menu {
                    ForEach([nil] + (active?.efforts ?? []), id: \.self) { (choice: String?) in
                        let isSelected = active?.effort?.lowercased() == choice?.lowercased()
                        Button {
                            if let active { draftSelection = active.withEffort(choice) }
                        } label: {
                            if isSelected {
                                Label(ComposerModelFormatters.effortLabelKo(choice), systemImage: "checkmark")
                            } else {
                                Text(ComposerModelFormatters.effortLabelKo(choice))
                            }
                        }
                    }
                } label: {
                    optionRow(
                        title: "생각하는 정도",
                        value: ComposerModelFormatters.effortLabelKo(active?.effort),
                        icon: active == nil ? nil : "chevron.down",
                        palette: palette
                    )
                }
                .buttonStyle(.plain)
                .disabled(active == nil)
                .accessibilityLabel("생각하는 정도")
                .accessibilityValue(ComposerModelFormatters.effortLabelKo(active?.effort))
                .accessibilityHint(effortDisabledReason ?? "")
                .accessibilityIdentifier("composer-option-effort")
                if let effortDisabledReason {
                    Text(effortDisabledReason)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u2)
                        .accessibilityIdentifier("composer-option-effort-reason")
                }
                if let speedModel {
                    let currentSpeedLabel = ComposerModelFormatters.serviceTierLabelKo(
                        id: speedModel.serviceTier,
                        in: speedModel
                    )
                    Button {
                        showsSpeedOptions.toggle()
                    } label: {
                        optionRow(
                            title: "속도",
                            value: currentSpeedLabel,
                            icon: showsSpeedOptions ? "chevron.up" : "chevron.down",
                            palette: palette
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("속도")
                    .accessibilityValue(currentSpeedLabel)
                    .accessibilityHint("응답 속도를 고릅니다")
                    .accessibilityIdentifier("composer-option-speed")
                    if showsSpeedOptions {
                        VStack(alignment: .leading, spacing: 0) {
                            let standardSelected = ModelServiceTier.normalizedSelectedId(speedModel.serviceTier) == nil
                            radioButton(
                                title: "보통",
                                subtitle: nil,
                                badge: nil,
                                isSelected: standardSelected,
                                palette: palette
                            ) {
                                draftSelection = speedModel.withServiceTier(nil)
                                showsSpeedOptions = false
                            }
                            .accessibilityIdentifier("composer-speed-option-standard")
                            ForEach(speedModel.serviceTiers) { tier in
                                let isSelected = tier.matchesId(speedModel.serviceTier)
                                radioButton(
                                    title: ComposerModelFormatters.serviceTierLabelKo(tier),
                                    subtitle: tier.description,
                                    badge: nil,
                                    isSelected: isSelected,
                                    palette: palette
                                ) {
                                    draftSelection = speedModel.withServiceTier(tier.id)
                                    showsSpeedOptions = false
                                }
                                .accessibilityIdentifier("composer-speed-option-\(tier.id)")
                            }
                        }
                        .padding(.horizontal, AgentFlowSpace.u2)
                        .padding(.bottom, AgentFlowSpace.u2)
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("composer-option-speed-list")
                    }
                }
                Button {
                    showsPermissionDetail.toggle()
                } label: {
                    optionRow(title: "실행 권한", value: permission.value, icon: "info.circle", palette: palette)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("실행 권한")
                .accessibilityValue(permission.value)
                .accessibilityHint(showsPermissionDetail ? "권한 설명 접기" : "권한 설명 보기")
                .accessibilityIdentifier("composer-option-permission")
                if showsPermissionDetail {
                    Text(permission.detail)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u3)
                        .accessibilityIdentifier("composer-option-permission-detail")
                }
            }
            .background(rowShape.fill(palette.s2))
        }
        .onChange(of: speedModel == nil) { _, unavailable in
            if unavailable {
                showsSpeedOptions = false
            }
        }
    }

    private func optionRow(title: String, value: String, icon: String?, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            Text(title)
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg)
            Spacer(minLength: AgentFlowSpace.u2)
            Text(value)
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg3)
                .multilineTextAlignment(.trailing)
            if let icon {
                Image(systemName: icon)
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .foregroundStyle(palette.fg3)
                    .accessibilityHidden(true)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg, alignment: .leading)
        .contentShape(Rectangle())
    }
}
