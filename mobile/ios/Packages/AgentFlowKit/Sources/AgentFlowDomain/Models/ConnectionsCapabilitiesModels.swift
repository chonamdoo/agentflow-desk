import Foundation

public struct ServerChannelCapability: Equatable, Sendable, Identifiable, Hashable {
    public let id: String
    public let canReceive: Bool
    public let canDraft: Bool
    public let canSendAfterApproval: Bool
    public let supportsSmtp: Bool
    public let readOnlyMode: Bool
    public let requiresDesktopSetup: Bool
    public let supportsAutoIngest: Bool

    public init(
        id: String,
        canReceive: Bool,
        canDraft: Bool,
        canSendAfterApproval: Bool,
        supportsSmtp: Bool,
        readOnlyMode: Bool,
        requiresDesktopSetup: Bool,
        supportsAutoIngest: Bool
    ) {
        self.id = id
        self.canReceive = canReceive
        self.canDraft = canDraft
        self.canSendAfterApproval = canSendAfterApproval
        self.supportsSmtp = supportsSmtp
        self.readOnlyMode = readOnlyMode
        self.requiresDesktopSetup = requiresDesktopSetup
        self.supportsAutoIngest = supportsAutoIngest
    }

    public static func normalizeChannelId(_ raw: String) -> String {
        let lower = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower == "imap_smtp" || lower == "imap / smtp" || lower == "smtp" {
            return "imap"
        }
        return lower
    }
}

public struct McpConnectionsCapability: Equatable, Sendable, Hashable {
    public let scopeModes: [String]
    public let desktopOnlyInstall: Bool

    public init(scopeModes: [String], desktopOnlyInstall: Bool) {
        self.scopeModes = scopeModes
        self.desktopOnlyInstall = desktopOnlyInstall
    }
}

public struct ExternalBotCatalogEntry: Equatable, Sendable, Identifiable, Hashable {
    public let id: String
    public let status: String

    public init(id: String, status: String) {
        self.id = id
        self.status = status
    }
}

public struct ExternalBotsCapability: Equatable, Sendable, Hashable {
    public let pairingSupported: Bool
    public let optInDefaultOff: Bool
    public let fixedSecurityLocks: [String]
    public let oneClickRevoke: Bool
    public let catalog: [ExternalBotCatalogEntry]

    public init(
        pairingSupported: Bool,
        optInDefaultOff: Bool,
        fixedSecurityLocks: [String],
        oneClickRevoke: Bool,
        catalog: [ExternalBotCatalogEntry]
    ) {
        self.pairingSupported = pairingSupported
        self.optInDefaultOff = optInDefaultOff
        self.fixedSecurityLocks = fixedSecurityLocks
        self.oneClickRevoke = oneClickRevoke
        self.catalog = catalog
    }
}

public struct ConnectionsCapabilities: Equatable, Sendable, Hashable {
    public let channels: [ServerChannelCapability]
    public let mcp: McpConnectionsCapability
    public let externalBots: ExternalBotsCapability

    public init(
        channels: [ServerChannelCapability],
        mcp: McpConnectionsCapability,
        externalBots: ExternalBotsCapability
    ) {
        self.channels = channels
        self.mcp = mcp
        self.externalBots = externalBots
    }

    public func channel(for kind: String) -> ServerChannelCapability? {
        let target = ServerChannelCapability.normalizeChannelId(kind)
        return channels.first { ServerChannelCapability.normalizeChannelId($0.id) == target }
    }
}
