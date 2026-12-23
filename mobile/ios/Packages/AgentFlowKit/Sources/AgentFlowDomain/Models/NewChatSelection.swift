public struct NewChatSelection: Sendable, Equatable {
    public let accounts: [AccountFailoverProvider: String]
    private let picks: [AccountFailoverProvider: Int]
    private let labels: [AccountFailoverProvider: String]

    public static let empty = NewChatSelection(accounts: [:], picks: [:], labels: [:])

    private init(
        accounts: [AccountFailoverProvider: String],
        picks: [AccountFailoverProvider: Int],
        labels: [AccountFailoverProvider: String]
    ) {
        self.accounts = accounts
        self.picks = picks
        self.labels = labels
    }

    public init(_ settings: AccountFailoverSettingsSlice) {
        let accounts = settings.allowConversationAccountSwitch ? settings.selectedNewChatAccounts : [:]
        var labels: [AccountFailoverProvider: String] = [:]
        for slice in settings.slices {
            labels[slice.provider] = slice.allAccounts.first { $0.id == accounts[slice.provider] }?.displayLabel
        }
        self.init(accounts: accounts, picks: settings.newChatPicks, labels: labels)
    }

    public func account(defaultProvider: String?) -> NewChatAccount? {
        guard var account = NewChatAccount.resolve(defaultProvider: defaultProvider, selected: accounts),
              let provider = AccountFailoverProvider(wire: account.provider) else { return nil }
        account.pick = picks[provider] ?? 0
        return account
    }

    public func startLabel(defaultProvider: String?) -> String {
        if let account = account(defaultProvider: defaultProvider),
           let provider = AccountFailoverProvider(wire: account.provider) {
            return "시작 AI: \(provider.displayName) · \(labels[provider] ?? "고른 계정")"
        }
        guard let defaultProvider, !defaultProvider.isEmpty else { return "시작 AI: 컴퓨터에 정한 기본 AI" }
        return "시작 AI: \(AccountFailoverProvider(wire: defaultProvider)?.displayName ?? defaultProvider) · 기본 계정"
    }
}
