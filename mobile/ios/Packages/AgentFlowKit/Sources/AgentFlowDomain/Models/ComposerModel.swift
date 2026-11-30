public struct ComposerModel: Decodable, Hashable, Sendable {
    public let accountId: String
    public let provider: String
    public let model: String
    public let label: String

    public init(accountId: String, provider: String, model: String, label: String) {
        self.accountId = accountId
        self.provider = provider
        self.model = model
        self.label = label
    }
}

public enum ComposerModelTarget: Equatable, Sendable {
    case bot(String)
    case session(String)
}
