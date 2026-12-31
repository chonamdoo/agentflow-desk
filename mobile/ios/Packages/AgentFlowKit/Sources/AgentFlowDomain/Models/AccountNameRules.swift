import Foundation

public enum AccountNameInvalidReason: String, Sendable, Equatable {
    case empty
    case blank
    case invalid
    case reserved
    case duplicate
}

public enum AccountNameValidation: Sendable, Equatable {
    case valid(String)
    case invalid(reason: AccountNameInvalidReason, message: String)

    public var isValid: Bool {
        if case .valid = self { return true }
        return false
    }

    public var normalizedName: String? {
        if case .valid(let name) = self { return name }
        return nil
    }

    public var message: String? {
        if case .invalid(_, let message) = self { return message }
        return nil
    }
}

public enum AccountNameRules {
    public static let maxLength = 14
    public static let defaultHint = "이 계정을 구분할 이름을 14자 이내로 입력해 주세요."
    public static let emptyMessage = "계정 이름을 입력해 주세요."
    public static let invalidMessage = "글자, 숫자, 공백, 점, 밑줄, 붙임표로 14자까지 입력해 주세요."
    public static let reservedMessage = "자동으로 붙는 번호 대신 직접 정한 이름을 입력해 주세요."
    public static let duplicateMessage = "이 서비스에서 이미 쓰는 이름이에요. 다른 이름을 입력해 주세요."

    private static let hasLetterOrNumber = try? NSRegularExpression(pattern: "[\\p{L}\\p{N}]")
    private static let allowedPattern = try? NSRegularExpression(pattern: "\\A[\\p{L}\\p{N} _.-]+\\z")
    private static let reservedPattern = try? NSRegularExpression(
        pattern: "\\A(계정|account) *[0-9]+\\z",
        options: [.caseInsensitive]
    )
    private static let asciiTwoLetters = try? NSRegularExpression(pattern: "\\A[A-Za-z]{2}")
    private static let emailPattern = try? NSRegularExpression(pattern: "\\S+@\\S+\\.\\S+")
    private static let pathPattern = try? NSRegularExpression(
        pattern: "(?:^|\\s)(?:/|~/?|[A-Za-z]:\\\\)\\S+|/(?:Users|home|private|var|tmp|opt|etc)/\\S+",
        options: [.caseInsensitive]
    )
    private static let tokenPattern = try? NSRegularExpression(
        pattern: "(?:\\b(?:bearer|basic)\\s+[A-Za-z0-9._~+/=-]{12,}|\\b(?:sk|pk|rk|gh[pousr]|xox[baprs])[-_][A-Za-z0-9_.-]{12,}|\\bAIza[A-Za-z0-9_-]{16,}|\\bya29\\.[A-Za-z0-9_.-]{10,}|\\beyJ[A-Za-z0-9_-]{10,}\\.[A-Za-z0-9_-]{10,})",
        options: [.caseInsensitive]
    )

    public static func normalize(_ raw: String) -> String {
        raw.precomposedStringWithCanonicalMapping
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: " +", with: " ", options: .regularExpression)
    }

    public static func isSafeDisplayName(_ raw: String) -> Bool {
        let name = normalize(raw)
        guard !name.isEmpty else { return false }
        if name.unicodeScalars.contains(where: { CharacterSet.controlCharacters.contains($0) }) {
            return false
        }
        if name.contains("://") || name.contains(":\\") || name.hasPrefix("/") || name.hasPrefix("~/") {
            return false
        }
        let fullRange = NSRange(name.startIndex..., in: name)
        if emailPattern?.firstMatch(in: name, range: fullRange) != nil {
            return false
        }
        if pathPattern?.firstMatch(in: name, range: fullRange) != nil {
            return false
        }
        if tokenPattern?.firstMatch(in: name, range: fullRange) != nil {
            return false
        }
        return true
    }

    public static func safeDisplayAlias(displayAlias: String?, label: String) -> String {
        if let displayAlias, isSafeDisplayName(displayAlias) {
            return normalize(displayAlias)
        }
        if isSafeDisplayName(label) {
            return normalize(label)
        }
        return ""
    }

    public static func mark(_ raw: String) -> String {
        let name = normalize(raw)
        guard !name.isEmpty else { return "" }
        let fullRange = NSRange(name.startIndex..., in: name)
        if let match = asciiTwoLetters?.firstMatch(in: name, range: fullRange),
           let range = Range(match.range, in: name) {
            return name[range].uppercased()
        }
        return name.unicodeScalars.first.map(String.init) ?? ""
    }

    public static func validate(_ raw: String, existingNames: [String]) -> AccountNameValidation {
        let name = normalize(raw)
        if name.isEmpty {
            return .invalid(reason: raw.isEmpty ? .empty : .blank, message: emptyMessage)
        }
        let fullRange = NSRange(name.startIndex..., in: name)
        let hasValidChars = (hasLetterOrNumber?.firstMatch(in: name, range: fullRange) != nil)
            && (allowedPattern?.firstMatch(in: name, range: fullRange) != nil)
        if name.unicodeScalars.count > maxLength || !hasValidChars || !isSafeDisplayName(name) {
            return .invalid(reason: .invalid, message: invalidMessage)
        }
        if reservedPattern?.firstMatch(in: name, range: fullRange) != nil {
            return .invalid(reason: .reserved, message: reservedMessage)
        }
        let lowered = name.lowercased()
        if existingNames.contains(where: { normalize($0).lowercased() == lowered }) {
            return .invalid(reason: .duplicate, message: duplicateMessage)
        }
        return .valid(name)
    }

    public static func badges(for accounts: [(id: String, alias: String)]) -> [String: String] {
        guard accounts.count >= 2 else {
            return Dictionary(accounts.map { ($0.id, "") }, uniquingKeysWith: { first, _ in first })
        }
        var groups: [String: [String]] = [:]
        for entry in accounts {
            let key = mark(entry.alias)
            groups[key, default: []].append(entry.id)
        }
        for key in groups.keys {
            groups[key]?.sort()
        }
        var result: [String: String] = [:]
        for entry in accounts {
            let key = mark(entry.alias)
            let ids = groups[key] ?? [entry.id]
            let index = (ids.firstIndex(of: entry.id) ?? 0) + 1
            if key.isEmpty {
                result[entry.id] = "#\(index)"
            } else if ids.count == 1 {
                result[entry.id] = key
            } else {
                result[entry.id] = "\(key)\(index)"
            }
        }
        return result
    }

    public static func previewBadge(for candidateName: String, existingAliases: [String]) -> String {
        guard !existingAliases.isEmpty else { return "" }
        let sentinel = "\u{FFFF}"
        var entries = existingAliases.enumerated().map { index, alias in
            (id: "existing-\(index)", alias: alias)
        }
        entries.append((id: sentinel, alias: candidateName))
        return badges(for: entries)[sentinel] ?? ""
    }
}

public struct AccountKey: Hashable, Sendable {
    public let provider: String
    public let accountId: String

    public init(provider: String, accountId: String) {
        self.provider = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.accountId = accountId.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

public struct ComposerAccountInfo: Identifiable, Hashable, Sendable {
    public let id: String
    public let provider: String
    public let providerName: String
    public let alias: String
    public let defaultDisplayNumber: Int?
    public let badge: String
    public let priority: Int
    public let quotaSummary: String?

    public var key: AccountKey {
        AccountKey(provider: provider, accountId: id)
    }

    public var displayName: String {
        if !alias.isEmpty { return alias }
        if let defaultDisplayNumber { return "계정 \(defaultDisplayNumber)" }
        return badge.isEmpty ? providerName : badge
    }

    public init(
        id: String,
        provider: String,
        providerName: String,
        alias: String,
        defaultDisplayNumber: Int?,
        badge: String,
        priority: Int = 0,
        quotaSummary: String? = nil
    ) {
        self.id = id
        self.provider = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.providerName = providerName
        self.alias = alias
        self.defaultDisplayNumber = defaultDisplayNumber
        self.badge = badge
        self.priority = priority
        self.quotaSummary = quotaSummary
    }
}

public enum ComposerAccountResolution: Equatable, Sendable {
    case single(ComposerAccountInfo)
    case multi(ComposerAccountInfo)
    case unknown
    case unspecified
}

public struct ComposerAccountDirectory: Equatable, Sendable {
    public static let unloaded = ComposerAccountDirectory(accountsByProvider: [:], hasLoaded: false)
    public static let hostDefaultAlias = "서버 기본 로그인"
    public static let hostDefaultBadge = "@"

    public static func isHostDefaultAccountId(_ accountId: String, provider: String) -> Bool {
        let cleanProvider = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanAccountId = accountId.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return !cleanProvider.isEmpty && cleanAccountId == "host:\(cleanProvider)"
    }

    public static func isExplicitLegacyDefaultAccountId(_ accountId: String, provider: String) -> Bool {
        let cleanProvider = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanAccountId = accountId.trimmingCharacters(in: .whitespacesAndNewlines)
        return !cleanProvider.isEmpty && cleanAccountId == "default:\(cleanProvider)"
    }

    public let hasLoaded: Bool
    private let accountsByProvider: [String: [ComposerAccountInfo]]
    private let lookup: [AccountKey: ComposerAccountInfo]
    private let registeredSubscriptionProviders: Set<String>
    private let registeredAccountKeys: Set<AccountKey>
    private let rawLabelsByKey: [AccountKey: String]

    public init(
        accountsByProvider: [String: [ComposerAccountInfo]],
        hasLoaded: Bool,
        registeredSubscriptionProviders: Set<String> = [],
        rawLabelsByKey: [AccountKey: String] = [:],
        registeredAccountKeys: Set<AccountKey> = []
    ) {
        self.hasLoaded = hasLoaded
        self.accountsByProvider = accountsByProvider
        self.registeredSubscriptionProviders = registeredSubscriptionProviders
        self.registeredAccountKeys = registeredAccountKeys
        self.rawLabelsByKey = rawLabelsByKey
        var map: [AccountKey: ComposerAccountInfo] = [:]
        for items in accountsByProvider.values {
            for item in items {
                map[item.key] = item
            }
        }
        self.lookup = map
    }

    public init(accounts: [ProviderAccountItem], hasLoaded: Bool) {
        var rawLabels: [AccountKey: String] = [:]
        var registeredProviders = Set<String>()
        var registeredKeys = Set<AccountKey>()
        var connected: [ProviderAccountItem] = []
        for item in accounts {
            let provider = item.provider.wire.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let key = AccountKey(provider: provider, accountId: item.id)
            registeredKeys.insert(key)
            let trimmedLabel = item.label.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmedLabel.isEmpty {
                rawLabels[key] = trimmedLabel
            }
            if item.isSubscriptionCli {
                registeredProviders.insert(provider)
            }
            if item.isConnectedSubscriptionAccount {
                connected.append(item)
            }
        }
        let grouped = Dictionary(grouping: connected) {
            $0.provider.wire.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
        var resolved: [String: [ComposerAccountInfo]] = [:]
        for (provider, items) in grouped {
            let sorted = items.sorted { lhs, rhs in
                if lhs.priority != rhs.priority { return lhs.priority < rhs.priority }
                let leftOrd = lhs.defaultDisplayNumber ?? Int.max
                let rightOrd = rhs.defaultDisplayNumber ?? Int.max
                if leftOrd != rightOrd { return leftOrd < rightOrd }
                return lhs.id < rhs.id
            }
            let infos = sorted.map { item in
                let alias = AccountNameRules.safeDisplayAlias(displayAlias: item.displayAlias, label: item.label)
                let quota: String? = {
                    if item.isApiKeyBilling { return nil }
                    if !item.quotaWindows.isEmpty {
                        return item.quotaWindows.map { win in
                            "\(win.label) \(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: win.remainingPercent, isLimited: win.isLimited))"
                        }.joined(separator: " · ")
                    }
                    if item.remainingPercent != nil || item.isLimited {
                        return FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: item.remainingPercent, isLimited: item.isLimited)
                    }
                    return nil
                }()
                return ComposerAccountInfo(
                    id: item.id,
                    provider: provider,
                    providerName: item.providerName,
                    alias: alias,
                    defaultDisplayNumber: item.defaultDisplayNumber,
                    badge: "",
                    priority: item.priority,
                    quotaSummary: quota
                )
            }
            resolved[provider] = Self.rebadged(infos)
        }
        self.init(
            accountsByProvider: resolved,
            hasLoaded: hasLoaded,
            registeredSubscriptionProviders: registeredProviders,
            rawLabelsByKey: rawLabels,
            registeredAccountKeys: registeredKeys
        )
    }

    public static func fallback(from models: [ComposerModel], providers: ProviderDirectory) -> ComposerAccountDirectory {
        var seenByProvider: [String: [(id: String, alias: String, providerName: String)]] = [:]
        var seenKeys = Set<AccountKey>()
        for model in models where !model.isDefaultReset {
            let key = AccountKey(provider: model.provider, accountId: model.accountId)
            guard !key.provider.isEmpty, !key.accountId.isEmpty, seenKeys.insert(key).inserted else { continue }
            let providerName: String = {
                if let label = model.providerLabel?.trimmingCharacters(in: .whitespacesAndNewlines), !label.isEmpty {
                    return label
                }
                return providers.name(for: key.provider)
            }()
            let extractedAlias: String = {
                let parts = model.label.components(separatedBy: " · ")
                guard parts.count >= 2 else { return "" }
                let candidate = AccountNameRules.normalize(parts[0])
                guard !candidate.isEmpty,
                      candidate.caseInsensitiveCompare(providerName) != .orderedSame,
                      candidate.caseInsensitiveCompare(key.provider) != .orderedSame,
                      AccountNameRules.isSafeDisplayName(candidate) else {
                    return ""
                }
                return candidate
            }()
            let finalAlias = extractedAlias.isEmpty && isHostDefaultAccountId(key.accountId, provider: key.provider)
                ? hostDefaultAlias
                : extractedAlias
            seenByProvider[key.provider, default: []].append((id: key.accountId, alias: finalAlias, providerName: providerName))
        }
        var resolved: [String: [ComposerAccountInfo]] = [:]
        for (provider, items) in seenByProvider {
            let infos = items.enumerated().map { index, item in
                ComposerAccountInfo(
                    id: item.id,
                    provider: provider,
                    providerName: item.providerName,
                    alias: item.alias,
                    defaultDisplayNumber: nil,
                    badge: "",
                    priority: index,
                    quotaSummary: nil
                )
            }
            resolved[provider] = rebadged(infos)
        }
        return ComposerAccountDirectory(accountsByProvider: resolved, hasLoaded: !resolved.isEmpty)
    }

    public func mergingHostDefaults(from models: [ComposerModel], providers: ProviderDirectory) -> ComposerAccountDirectory {
        guard hasLoaded else {
            return Self.fallback(from: models, providers: providers)
        }
        var updated = accountsByProvider
        var seenAdded = Set<AccountKey>()
        var didChange = false
        for model in models where !model.isDefaultReset {
            let key = AccountKey(provider: model.provider, accountId: model.accountId)
            guard Self.isHostDefaultAccountId(key.accountId, provider: key.provider),
                  lookup[key] == nil,
                  !registeredAccountKeys.contains(key),
                  seenAdded.insert(key).inserted else {
                continue
            }
            let providerName: String = {
                if let label = model.providerLabel?.trimmingCharacters(in: .whitespacesAndNewlines), !label.isEmpty {
                    return label
                }
                if let existing = updated[key.provider]?.first?.providerName, !existing.isEmpty {
                    return existing
                }
                return providers.name(for: key.provider)
            }()
            let info = Self.hostDefaultInfo(accountId: key.accountId, provider: key.provider, providerName: providerName)
            var items = updated[key.provider] ?? []
            items.append(info)
            updated[key.provider] = Self.rebadged(items)
            didChange = true
        }
        guard didChange else { return self }
        return ComposerAccountDirectory(
            accountsByProvider: updated,
            hasLoaded: hasLoaded,
            registeredSubscriptionProviders: registeredSubscriptionProviders,
            rawLabelsByKey: rawLabelsByKey,
            registeredAccountKeys: registeredAccountKeys
        )
    }

    public func rawLabel(provider: String, accountId: String) -> String? {
        let key = AccountKey(provider: provider, accountId: accountId)
        guard !key.provider.isEmpty, !key.accountId.isEmpty else { return nil }
        return rawLabelsByKey[key]
    }

    public func accounts(for provider: String) -> [ComposerAccountInfo] {
        let key = provider.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return accountsByProvider[key] ?? []
    }

    public func accountCount(for provider: String) -> Int {
        accounts(for: provider).count
    }

    public func isMultiAccount(provider: String) -> Bool {
        accountCount(for: provider) >= 2
    }

    public var hasAnyMultiAccount: Bool {
        accountsByProvider.values.contains { $0.count >= 2 }
    }

    public func account(provider: String, accountId: String) -> ComposerAccountInfo? {
        let key = AccountKey(provider: provider, accountId: accountId)
        guard !key.provider.isEmpty, !key.accountId.isEmpty else { return nil }
        return lookup[key]
    }

    public func isRegisteredAccount(provider: String, accountId: String) -> Bool {
        let key = AccountKey(provider: provider, accountId: accountId)
        guard !key.provider.isEmpty, !key.accountId.isEmpty else { return false }
        return registeredAccountKeys.contains(key)
    }

    private func hasRegisteredAccount(for cleanProvider: String) -> Bool {
        if registeredAccountKeys.contains(where: { $0.provider == cleanProvider }) {
            return true
        }
        let items = accountsByProvider[cleanProvider] ?? []
        return items.contains { !Self.isHostDefaultAccountId($0.id, provider: cleanProvider) }
    }

    public func resolve(provider: String?, accountId: String?, hostLoginInUse: Bool = false) -> ComposerAccountResolution {
        let cleanProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let cleanAccountId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !cleanProvider.isEmpty else { return .unspecified }
        guard hasLoaded else { return .unspecified }
        let providerAccounts = accountsByProvider[cleanProvider] ?? []
        let hasRegistered = hasRegisteredAccount(for: cleanProvider)
        if cleanAccountId.isEmpty {
            if hostLoginInUse {
                if !hasRegistered {
                    return .single(Self.hostDefaultInfo(provider: cleanProvider, providerName: cleanProvider))
                }
                return .multi(Self.hostDefaultInfo(
                    accountId: nil,
                    provider: cleanProvider,
                    providerName: providerAccounts.first?.providerName ?? cleanProvider,
                    badge: Self.hostDefaultBadge
                ))
            }
            if providerAccounts.count == 1, let only = providerAccounts.first {
                return .single(only)
            }
            if providerAccounts.isEmpty, !registeredSubscriptionProviders.contains(cleanProvider) {
                return .single(Self.hostDefaultInfo(provider: cleanProvider, providerName: cleanProvider))
            }
            return .unknown
        }
        let accountKey = AccountKey(provider: cleanProvider, accountId: cleanAccountId)
        let isRegisteredSameId = registeredAccountKeys.contains(accountKey)
        if isRegisteredSameId, let matched = lookup[accountKey] {
            return providerAccounts.count >= 2 ? .multi(matched) : .single(matched)
        }
        if !isRegisteredSameId,
           Self.isExplicitLegacyDefaultAccountId(cleanAccountId, provider: cleanProvider) {
            if !hasRegistered {
                return .single(Self.hostDefaultInfo(
                    accountId: cleanAccountId,
                    provider: cleanProvider,
                    providerName: providerAccounts.first?.providerName ?? cleanProvider
                ))
            }
            return .multi(Self.hostDefaultInfo(
                accountId: cleanAccountId,
                provider: cleanProvider,
                providerName: providerAccounts.first?.providerName ?? cleanProvider,
                badge: Self.hostDefaultBadge
            ))
        }
        if let matched = lookup[accountKey] {
            return providerAccounts.count >= 2 ? .multi(matched) : .single(matched)
        }
        return .unknown
    }

    private static func hostDefaultInfo(
        accountId: String? = nil,
        provider: String,
        providerName: String,
        badge: String = ""
    ) -> ComposerAccountInfo {
        ComposerAccountInfo(
            id: accountId ?? "host:\(provider)",
            provider: provider,
            providerName: providerName,
            alias: hostDefaultAlias,
            defaultDisplayNumber: nil,
            badge: badge,
            priority: Int.max,
            quotaSummary: nil
        )
    }

    private static func rebadged(_ items: [ComposerAccountInfo]) -> [ComposerAccountInfo] {
        let badgeMap = AccountNameRules.badges(for: items.map { ($0.id, $0.alias) })
        return items.map { item in
            ComposerAccountInfo(
                id: item.id,
                provider: item.provider,
                providerName: item.providerName,
                alias: item.alias,
                defaultDisplayNumber: item.defaultDisplayNumber,
                badge: badgeMap[item.id] ?? "",
                priority: item.priority,
                quotaSummary: item.quotaSummary
            )
        }
    }
}
