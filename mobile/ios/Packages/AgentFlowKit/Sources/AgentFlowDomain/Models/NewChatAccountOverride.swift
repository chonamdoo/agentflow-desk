import Foundation

public struct NewChatAccountOverride: Equatable, Sendable {
    public static let unresolvedNotice =
        "연결된 컴퓨터에서 프로바이더 목록을 받지 못해 고른 계정을 적용할 수 없어 보내지 않았습니다. 연결을 확인한 뒤 다시 보내세요."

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
    ) -> NewChatAccountOverride? {
        if let defaultProvider {
            if let provider = providers.id(for: defaultProvider), let accountId = selected[provider] {
                return NewChatAccountOverride(provider: defaultProvider, accountId: accountId)
            }
            if providers.entries.isEmpty, !selected.isEmpty { return nil }
        } else if selected.count == 1, let only = selected.first {
            return NewChatAccountOverride(provider: only.key.wire, accountId: only.value)
        }
        return NewChatAccountOverride()
    }
}
