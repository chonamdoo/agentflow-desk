import Foundation

public enum TransportKind: String, Codable, Sendable, Equatable, Hashable {
    case tailscaleMagicDNS = "tailscale_magic_dns"
    case tailscaleCGNAT = "tailscale_cgnat"
    case lan = "lan"
    case loopback = "loopback"
    case external = "external"

    public var isTailscale: Bool {
        self == .tailscaleMagicDNS || self == .tailscaleCGNAT
    }

    public var displayLabel: String {
        switch self {
        case .tailscaleMagicDNS: return "Tailscale MagicDNS"
        case .tailscaleCGNAT: return "Tailscale VPN (100.64/10)"
        case .lan: return "Local Network"
        case .loopback: return "Loopback"
        case .external: return "Custom Host"
        }
    }
}

public enum MobileScope: String, Codable, Sendable, Equatable, Hashable {
    case standard = "mobile:standard"
    case readonly = "mobile:readonly"
}

public struct RemoteHostProfile: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let baseURL: URL
    public let tailscaleHost: String?
    public let lanHost: String?
    public let environmentId: String?
    public let scope: MobileScope
    public let agUiStreamTemplate: String
    public let transport: TransportKind
    public let lastVerifiedVersion: String?
    public let lastCheckedAt: Date?

    public init(
        id: String,
        label: String,
        baseURL: URL,
        tailscaleHost: String? = nil,
        lanHost: String? = nil,
        environmentId: String? = nil,
        scope: MobileScope = .standard,
        agUiStreamTemplate: String = "/api/ag-ui/bots/{botId}/stream",
        transport: TransportKind? = nil,
        lastVerifiedVersion: String? = nil,
        lastCheckedAt: Date? = nil
    ) {
        self.id = id
        self.label = label
        self.baseURL = baseURL
        self.tailscaleHost = tailscaleHost
        self.lanHost = lanHost
        self.environmentId = environmentId
        self.scope = scope
        self.agUiStreamTemplate = agUiStreamTemplate
        self.transport = transport ?? TailscaleAddressClassifier.classify(host: baseURL.host ?? "")
        self.lastVerifiedVersion = lastVerifiedVersion
        self.lastCheckedAt = lastCheckedAt
    }

    public func agUiStreamURL(botId: String, runId: String? = nil) -> URL? {
        let encodedBot = botId.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? botId
        let path = agUiStreamTemplate.replacingOccurrences(of: "{botId}", with: encodedBot)
        guard var components = URLComponents(url: baseURL, resolvingAgainstBaseURL: true) else {
            return nil
        }
        components.path = path.hasPrefix("/") ? path : "/\(path)"
        if let runId, !runId.isEmpty {
            components.queryItems = [URLQueryItem(name: "runId", value: runId)]
        }
        return components.url
    }
}

public enum TailscaleAddressClassifier {
    public static func isTailscaleMagicDNS(_ host: String) -> Bool {
        let normalized = normalizeHost(host)
        guard normalized.hasSuffix(".ts.net") else { return false }
        let prefix = normalized.dropLast(".ts.net".count)
        return !prefix.isEmpty && !prefix.hasSuffix(".") && !prefix.hasPrefix(".")
    }

    public static func isTailscaleCGNATIPv4(_ host: String) -> Bool {
        let normalized = normalizeHost(host)
        let parts = normalized.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 4 else { return false }
        let octets = parts.compactMap { UInt8($0) }
        guard octets.count == 4 else { return false }
        return octets[0] == 100 && octets[1] >= 64 && octets[1] <= 127
    }

    public static func isLoopback(_ host: String) -> Bool {
        let normalized = normalizeHost(host)
        return normalized == "localhost" || normalized == "127.0.0.1" || normalized == "::1"
    }

    public static func isPrivateLANIPv4(_ host: String) -> Bool {
        let normalized = normalizeHost(host)
        let parts = normalized.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 4 else { return false }
        let octets = parts.compactMap { UInt8($0) }
        guard octets.count == 4 else { return false }
        if octets[0] == 10 { return true }
        if octets[0] == 192 && octets[1] == 168 { return true }
        if octets[0] == 172 && octets[1] >= 16 && octets[1] <= 31 { return true }
        return false
    }

    public static func classify(host: String) -> TransportKind {
        if isTailscaleMagicDNS(host) { return .tailscaleMagicDNS }
        if isTailscaleCGNATIPv4(host) { return .tailscaleCGNAT }
        if isLoopback(host) { return .loopback }
        if isPrivateLANIPv4(host) || normalizeHost(host).hasSuffix(".local") { return .lan }
        return .external
    }

    private static func normalizeHost(_ host: String) -> String {
        host.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
            .lowercased()
    }
}

public struct PairingPayload: Sendable, Equatable, Hashable {
    public let primaryURL: URL
    public let tailscaleHost: String?
    public let lanHost: String?
    public let pairingCode: String?
    public let bearerToken: String?
    public let environmentId: String?
    public let scope: MobileScope
    public let version: String?
    public let agUiStreamTemplate: String

    public init(
        primaryURL: URL,
        tailscaleHost: String?,
        lanHost: String?,
        pairingCode: String?,
        bearerToken: String?,
        environmentId: String?,
        scope: MobileScope,
        version: String?,
        agUiStreamTemplate: String
    ) {
        self.primaryURL = primaryURL
        self.tailscaleHost = tailscaleHost
        self.lanHost = lanHost
        self.pairingCode = pairingCode
        self.bearerToken = bearerToken
        self.environmentId = environmentId
        self.scope = scope
        self.version = version
        self.agUiStreamTemplate = agUiStreamTemplate
    }

    public var preferredTransport: TransportKind {
        TailscaleAddressClassifier.classify(host: primaryURL.host ?? "")
    }
}

public enum PairingParseError: Error, Sendable, Equatable {
    case invalidURI
    case unsupportedScheme(String)
    case missingHost
    case invalidHostURL(String)
    case missingCredential
}

public enum PairingUriParser {
    private static let supportedSchemes: Set<String> = ["agentflow", "afdesk-pair"]

    public static func parse(_ raw: String) throws -> PairingPayload {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let components = URLComponents(string: trimmed),
              let rawScheme = components.scheme?.lowercased() else {
            throw PairingParseError.invalidURI
        }

        guard supportedSchemes.contains(rawScheme) else {
            throw PairingParseError.unsupportedScheme(rawScheme)
        }

        if rawScheme == "agentflow" {
            let routeHost = (components.host ?? "").lowercased()
            guard routeHost == "pair" || components.path.lowercased() == "/pair" else {
                throw PairingParseError.invalidURI
            }
        }

        let queryMap: [String: String] = (components.queryItems ?? []).reduce(into: [:]) { acc, item in
            if let value = item.value, !value.isEmpty {
                acc[item.name] = value
            }
        }

        let tailscaleHost = queryMap["tailscaleHost"]
        let lanHost = queryMap["lanHost"]
        let explicitURLString = queryMap["url"] ?? queryMap["host"] ?? tailscaleHost ?? lanHost

        guard let rawHost = explicitURLString, !rawHost.isEmpty else {
            throw PairingParseError.missingHost
        }

        let resolvedURL = try normalizeEndpointURL(rawHost)
        let pairingCode = queryMap["code"]
        let bearerToken = queryMap["token"]

        if pairingCode == nil && bearerToken == nil {
            throw PairingParseError.missingCredential
        }

        let scope = MobileScope(rawValue: queryMap["scope"] ?? "") ?? .standard
        let agUiTemplate = queryMap["agUiTemplate"] ?? "/api/ag-ui/bots/{botId}/stream"

        return PairingPayload(
            primaryURL: resolvedURL,
            tailscaleHost: tailscaleHost,
            lanHost: lanHost,
            pairingCode: pairingCode,
            bearerToken: bearerToken,
            environmentId: queryMap["env"],
            scope: scope,
            version: queryMap["version"],
            agUiStreamTemplate: agUiTemplate
        )
    }

    private static func normalizeEndpointURL(_ raw: String) throws -> URL {
        let candidate: String
        if raw.contains("://") {
            candidate = raw
        } else {
            let hostOnly = raw.split(separator: ":").first.map(String.init) ?? raw
            let scheme = TailscaleAddressClassifier.isTailscaleMagicDNS(hostOnly) ? "https" : "http"
            candidate = "\(scheme)://\(raw)"
        }

        guard let url = URL(string: candidate),
              let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = url.host,
              !host.isEmpty else {
            throw PairingParseError.invalidHostURL(raw)
        }
        return url
    }
}

public struct ServerHealth: Codable, Sendable, Equatable {
    public let ok: Bool
    public let name: String
    public let version: String
    public let uptimeSec: Double

    public init(ok: Bool, name: String, version: String, uptimeSec: Double) {
        self.ok = ok
        self.name = name
        self.version = version
        self.uptimeSec = uptimeSec
    }
}

public struct VpnInterfaceStatus: Sendable, Equatable {
    public let isConnected: Bool
    public let hasUtunInterface: Bool
    public let tailscaleIPv4: String?
    public let interfaceNames: [String]

    public init(
        isConnected: Bool,
        hasUtunInterface: Bool,
        tailscaleIPv4: String?,
        interfaceNames: [String]
    ) {
        self.isConnected = isConnected
        self.hasUtunInterface = hasUtunInterface
        self.tailscaleIPv4 = tailscaleIPv4
        self.interfaceNames = interfaceNames
    }
}
