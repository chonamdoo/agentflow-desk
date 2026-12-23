public struct NewChatSelection: Sendable, Equatable {
    public let accounts: [ProviderId: String]
    private let picks: [ProviderId: Int]
    private let labels: [ProviderId: String]

    public static let empty = NewChatSelection(accounts: [:], picks: [:], labels: [:])

    private init(
        accounts: [ProviderId: String],
        picks: [ProviderId: Int],
        labels: [ProviderId: String]
    ) {
        self.accounts = accounts
        self.picks = picks
        self.labels = labels
    }

    public init(_ settings: AccountFailoverSettingsSlice) {
        let accounts = settings.allowConversationAccountSwitch ? settings.selectedNewChatAccounts : [:]
        var labels: [ProviderId: String] = [:]
        for slice in settings.slices {
            labels[slice.provider] = slice.allAccounts.first { $0.id == accounts[slice.provider] }?.displayLabel
        }
        self.init(accounts: accounts, picks: settings.newChatPicks, labels: labels)
    }

    public func account(defaultProvider: String?, providers: ProviderDirectory) -> NewChatAccount? {
        guard var account = NewChatAccount.resolve(defaultProvider: defaultProvider, selected: accounts, providers: providers),
              let provider = providers.id(for: account.provider) else { return nil }
        account.pick = picks[provider] ?? 0
        return account
    }

    public func startLabel(defaultProvider: String?, providers: ProviderDirectory) -> String {
        if let account = account(defaultProvider: defaultProvider, providers: providers),
           let provider = providers.id(for: account.provider) {
            return "시작 AI: \(providers.name(for: provider)) · \(labels[provider] ?? "고른 계정")"
        }
        guard let defaultProvider, !defaultProvider.isEmpty else { return "시작 AI: 컴퓨터에 정한 기본 AI" }
        return "시작 AI: \(providers.name(for: defaultProvider)) · 기본 계정"
    }
}
