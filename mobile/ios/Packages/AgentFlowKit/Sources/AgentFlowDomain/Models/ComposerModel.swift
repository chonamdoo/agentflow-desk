import Foundation

public struct ComposerModel: Decodable, Hashable, Sendable {
    public let accountId: String
    public let provider: String
    public let providerLabel: String?
    public let model: String
    public let label: String
    public let efforts: [String]
    public let defaultEffort: String?
    public let effort: String?
    public let clearEffort: Bool

    private enum CodingKeys: String, CodingKey {
        case accountId
        case provider
        case providerLabel
        case model
        case label
        case efforts
        case defaultEffort
        case effort
    }

    public init(
        accountId: String,
        provider: String,
        model: String,
        label: String,
        providerLabel: String? = nil,
        efforts: [String] = [],
        defaultEffort: String? = nil,
        effort: String? = nil,
        clearEffort: Bool = false
    ) {
        self.accountId = accountId
        self.provider = provider
        self.providerLabel = providerLabel
        self.model = model
        self.label = label
        self.efforts = efforts
        self.defaultEffort = defaultEffort
        self.effort = effort
        self.clearEffort = clearEffort
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        accountId = try container.decode(String.self, forKey: .accountId)
        provider = try container.decode(String.self, forKey: .provider)
        providerLabel = try container.decodeIfPresent(String.self, forKey: .providerLabel)
        model = try container.decode(String.self, forKey: .model)
        label = try container.decode(String.self, forKey: .label)
        efforts = try container.decodeIfPresent([String].self, forKey: .efforts) ?? []
        defaultEffort = try container.decodeIfPresent(String.self, forKey: .defaultEffort)
        effort = try container.decodeIfPresent(String.self, forKey: .effort)
        clearEffort = false
    }

    public func withEffort(_ selectedEffort: String?) -> ComposerModel {
        let normalized = selectedEffort?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let cleaned = (normalized?.isEmpty == false) ? normalized : nil
        return ComposerModel(
            accountId: accountId,
            provider: provider,
            model: model,
            label: label,
            providerLabel: providerLabel,
            efforts: efforts,
            defaultEffort: defaultEffort,
            effort: cleaned,
            clearEffort: cleaned == nil
        )
    }

    public func preservingDefaultEffortState() -> ComposerModel {
        ComposerModel(
            accountId: accountId,
            provider: provider,
            model: model,
            label: label,
            providerLabel: providerLabel,
            efforts: efforts,
            defaultEffort: defaultEffort,
            effort: nil,
            clearEffort: false
        )
    }
}

public enum ComposerModelTarget: Equatable, Sendable {
    case bot(String)
    case session(String)
}

public struct ComposerUsageScope: Hashable, Sendable {
    let hostID: String
    let baseURL: URL
    let environmentID: String?
    public let sessionID: String

    public init(profile: RemoteHostProfile, sessionID: String) {
        hostID = profile.id
        baseURL = profile.baseURL
        environmentID = profile.environmentId
        self.sessionID = sessionID
    }
}

public struct ComposerUsage: Decodable, Sendable {
    public let usageStatus: String
    public let usedTokens: Int?
    public let remainingTokens: Int?
    public let contextWindowTokens: Int?
    public let usedPercent: Double?

    public var percent: Double? {
        guard usageStatus == "observed", let usedPercent, usedPercent.isFinite, usedPercent >= 0 else { return nil }
        return usedPercent
    }
}

public protocol ComposerUsageRepository: Sendable {
    func fetchContextUsage(for scope: ComposerUsageScope) async throws -> ComposerUsage?
}
