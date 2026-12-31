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
        if name.range(of: "\\S+@\\S+\\.\\S+", options: .regularExpression) != nil {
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
        if name.unicodeScalars.count > maxLength || !hasValidChars {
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

    public let hasLoaded: Bool
    private let accountsByProvider: [String: [ComposerAccountInfo]]
    private let lookup: [AccountKey: ComposerAccountInfo]

    public init(accountsByProvider: [String: [ComposerAccountInfo]], hasLoaded: Bool) {
        self.hasLoaded = hasLoaded
        self.accountsByProvider = accountsByProvider
        var map: [AccountKey: ComposerAccountInfo] = [:]
        for items in accountsByProvider.values {
            for item in items {
                map[item.key] = item
            }
        }
        self.lookup = map
    }

    public init(accounts: [ProviderAccountItem], hasLoaded: Bool) {
        let grouped = Dictionary(grouping: accounts) { $0.provider.wire.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
        var resolved: [String: [ComposerAccountInfo]] = [:]
        for (provider, items) in grouped {
            let sorted = items.sorted { lhs, rhs in
                if lhs.priority != rhs.priority { return lhs.priority < rhs.priority }
                let leftOrd = lhs.defaultDisplayNumber ?? Int.max
                let rightOrd = rhs.defaultDisplayNumber ?? Int.max
                if leftOrd != rightOrd { return leftOrd < rightOrd }
                return lhs.id < rhs.id
            }
            let badgeMap = AccountNameRules.badges(
                for: sorted.map {
                    (id: $0.id, alias: AccountNameRules.safeDisplayAlias(displayAlias: $0.displayAlias, label: $0.label))
                }
            )
            resolved[provider] = sorted.map { item in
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
                    badge: badgeMap[item.id] ?? "",
                    priority: item.priority,
                    quotaSummary: quota
                )
            }
        }
        self.init(accountsByProvider: resolved, hasLoaded: hasLoaded)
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
            seenByProvider[key.provider, default: []].append((id: key.accountId, alias: extractedAlias, providerName: providerName))
        }
        var resolved: [String: [ComposerAccountInfo]] = [:]
        for (provider, items) in seenByProvider {
            let badgeMap = AccountNameRules.badges(for: items.map { ($0.id, $0.alias) })
            resolved[provider] = items.enumerated().map { index, item in
                ComposerAccountInfo(
                    id: item.id,
                    provider: provider,
                    providerName: item.providerName,
                    alias: item.alias,
                    defaultDisplayNumber: nil,
                    badge: badgeMap[item.id] ?? "",
                    priority: index,
                    quotaSummary: nil
                )
            }
        }
        return ComposerAccountDirectory(accountsByProvider: resolved, hasLoaded: !resolved.isEmpty)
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

    public func resolve(provider: String?, accountId: String?) -> ComposerAccountResolution {
        let cleanProvider = provider?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let cleanAccountId = accountId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !cleanProvider.isEmpty else { return .unspecified }
        guard hasLoaded else { return .unspecified }
        let providerAccounts = accountsByProvider[cleanProvider] ?? []
        if cleanAccountId.isEmpty {
            return .unknown
        }
        guard let matched = lookup[AccountKey(provider: cleanProvider, accountId: cleanAccountId)] else {
            return .unknown
        }
        return providerAccounts.count >= 2 ? .multi(matched) : .single(matched)
    }
}
