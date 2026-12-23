import Foundation

public struct ProviderId: Hashable, Sendable, Identifiable {
    public let wire: String
    public var id: String { wire }

    public init(_ wire: String) {
        self.wire = wire
    }
}

public struct ProviderEntry: Hashable, Sendable {
    public let id: ProviderId
    public let displayName: String
    public let aliases: [String]
    public let usesLogin: Bool

    public init(id: ProviderId, displayName: String, aliases: [String] = [], usesLogin: Bool = true) {
        self.id = id
        self.displayName = displayName
        self.aliases = aliases
        self.usesLogin = usesLogin
    }
}

public struct ProviderDirectory: Hashable, Sendable {
    public static let undecidedName = "정해지지 않음"
    public static let missingListNotice = "연결된 컴퓨터에서 프로바이더 목록을 받지 못했습니다. 연결을 확인하세요."
    public static let noLoginNotice = "이 프로바이더는 로그인 계정을 쓰지 않습니다."

    public let entries: [ProviderEntry]

    public init(_ entries: [ProviderEntry] = []) {
        var seen = Set<ProviderId>()
        self.entries = entries.filter { seen.insert($0.id).inserted }
    }

    public func entry(_ raw: String?) -> ProviderEntry? {
        guard let key = Self.clean(raw) else { return nil }
        return entries.first { $0.id.wire.caseInsensitiveCompare(key) == .orderedSame }
            ?? entries.first { entry in
                entry.aliases.contains { $0.caseInsensitiveCompare(key) == .orderedSame }
            }
    }

    public func id(for raw: String?) -> ProviderId? {
        entry(raw)?.id ?? Self.clean(raw).map { ProviderId($0) }
    }

    public func name(for raw: String?) -> String {
        entry(raw)?.displayName ?? Self.clean(raw) ?? Self.undecidedName
    }

    public func name(for id: ProviderId) -> String {
        name(for: id.wire)
    }

    public func order(of raw: String) -> Int {
        entry(raw).flatMap { entries.firstIndex(of: $0) } ?? Int.max
    }

    private static func clean(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }
}

public struct NewChatAccountOverride: Equatable, Sendable {
    public let provider: String?
    public let accountId: String?

    public init(provider: String? = nil, accountId: String? = nil) {
        self.provider = provider
        self.accountId = accountId
    }

    public static func resolve(
        defaultProvider: String?,
        selected: [ProviderId: String],
        providers: ProviderDirectory
    ) -> NewChatAccountOverride {
        if let defaultProvider,
           let provider = providers.id(for: defaultProvider),
           let accountId = selected[provider] {
            return NewChatAccountOverride(provider: defaultProvider, accountId: accountId)
        }
        if defaultProvider == nil, selected.count == 1, let only = selected.first {
            return NewChatAccountOverride(provider: only.key.wire, accountId: only.value)
        }
        return NewChatAccountOverride()
    }
}
