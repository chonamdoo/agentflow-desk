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
        case .lan: return "같은 네트워크(LAN)"
        case .loopback: return "이 컴퓨터(로컬)"
        case .external: return "직접 입력한 주소"
        }
    }
}

public enum MobileScope: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case standard = "mobile:standard"
    case readonly = "mobile:readonly"

    public var canMutateQaAndHost: Bool {
        self == .standard
    }

    public var localizedLabelKo: String {
        switch self {
        case .standard: return "승인·검토"
        case .readonly: return "보기만"
        }
    }

    /// One-line summary of what the granted scope lets this phone do.
    public var permissionSummaryKo: String {
        switch self {
        case .standard: return "표준 접근 · 조회·승인"
        case .readonly: return "읽기 전용"
        }
    }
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

    public static let pathSegmentAllowedCharacters: CharacterSet = {
        var set = CharacterSet.alphanumerics
        set.insert(charactersIn: "-._~")
        return set
    }()

    public static func encodePathSegment(_ raw: String) -> String? {
        guard !raw.isEmpty, raw != ".", raw != ".." else {
            return nil
        }
        return raw.addingPercentEncoding(withAllowedCharacters: pathSegmentAllowedCharacters)
    }

    public static func canonicalProfileId(for url: URL) -> String {
        let scheme = (url.scheme ?? "https").lowercased()
        let host = (url.host ?? "unknown").lowercased()
        let formattedHost = host.contains(":") ? "[\(host)]" : host
        if let port = url.port {
            let isDefaultPort = (scheme == "https" && port == 443) || (scheme == "http" && port == 80)
            if !isDefaultPort {
                return "\(scheme)://\(formattedHost):\(port)"
            }
        }
        return "\(scheme)://\(formattedHost)"
    }

    public func agUiStreamURL(botId: String, runId: String? = nil) -> URL? {
        guard PairingUriParser.isValidAgUiTemplate(agUiStreamTemplate),
              let encodedBot = RemoteHostProfile.encodePathSegment(botId) else {
            return nil
        }
        let encodedPath = agUiStreamTemplate.replacingOccurrences(of: "{botId}", with: encodedBot)
        guard var components = URLComponents(url: baseURL, resolvingAgainstBaseURL: true) else {
            return nil
        }
        components.percentEncodedPath = encodedPath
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
    public let expiresAt: Date?

    public init(
        primaryURL: URL,
        tailscaleHost: String?,
        lanHost: String?,
        pairingCode: String?,
        bearerToken: String?,
        environmentId: String?,
        scope: MobileScope,
        version: String?,
        agUiStreamTemplate: String,
        expiresAt: Date? = nil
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
        self.expiresAt = expiresAt
    }

    public func isExpired(at now: Date) -> Bool {
        guard let expiresAt else { return false }
        return now >= expiresAt
    }

    /// Countdown copy for the QR ticket; a QR without `expiresAt` gets no numeric seconds.
    public func expiryLabelKo(now: Date) -> String {
        guard let expiresAt else { return "1회용 QR" }
        let remaining = Int(expiresAt.timeIntervalSince(now).rounded(.up))
        guard remaining > 0 else { return "QR 유효 시간이 지났어요" }
        guard remaining >= 60 else { return "QR 유효 시간 \(remaining)초 남음" }
        let seconds = remaining % 60
        let minutes = remaining / 60
        return seconds == 0 ? "QR 유효 시간 \(minutes)분 남음" : "QR 유효 시간 \(minutes)분 \(seconds)초 남음"
    }

    public var preferredTransport: TransportKind {
        TailscaleAddressClassifier.classify(host: primaryURL.host ?? "")
    }

    public var canonicalProfileId: String {
        RemoteHostProfile.canonicalProfileId(for: primaryURL)
    }
}

public struct PendingPairingConfirmation: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let rawURI: String
    public let payload: PairingPayload
    public let targetHost: String
    public let transport: TransportKind
    public let existingProfile: RemoteHostProfile?

    public init(
        rawURI: String,
        payload: PairingPayload,
        existingProfile: RemoteHostProfile?
    ) {
        self.id = payload.canonicalProfileId
        self.rawURI = rawURI
        self.payload = payload
        self.targetHost = payload.primaryURL.absoluteString
        self.transport = payload.preferredTransport
        self.existingProfile = existingProfile
    }

    public var willOverwriteExistingProfile: Bool {
        existingProfile != nil
    }

    public var redactedSummaryURI: String {
        PairingVerification.redactedSummaryURI(for: payload)
    }
}

public enum PairingParseError: Error, Sendable, Equatable, LocalizedError {
    case invalidURI
    case unsupportedScheme(String)
    case missingHost
    case invalidHostURL(String)
    case externalHostNotAllowed(String)
    case insecureSchemeRequiredHTTPS(String)
    case invalidEndpointComponents(String)
    case invalidAgUiTemplate(String)
    case missingCredential

    public var errorDescription: String? {
        switch self {
        case .invalidURI:
            return "연결 주소 형식이 올바르지 않습니다."
        case .unsupportedScheme(let scheme):
            return "지원하지 않는 연결 주소 방식입니다: \(scheme)."
        case .missingHost:
            return "연결 주소에 호스트가 없습니다."
        case .invalidHostURL(let host):
            return "올바르지 않은 호스트 주소입니다: \(host)."
        case .externalHostNotAllowed(let host):
            return "외부 공개 주소로는 연결할 수 없습니다: \(host)."
        case .insecureSchemeRequiredHTTPS(let host):
            return "이 호스트는 보안 연결(HTTPS)이 필요합니다: \(host)."
        case .invalidEndpointComponents(let host):
            return "호스트 주소에 사용자 정보, 쿼리 또는 프래그먼트를 넣을 수 없습니다: \(host)."
        case .invalidAgUiTemplate(let template):
            return "지원하지 않는 스트림 경로 형식입니다: \(template)."
        case .missingCredential:
            return "연결 코드 또는 세션 토큰이 없습니다."
        }
    }
}

public enum PairingUriParser {
    private static let supportedSchemes: Set<String> = ["agentflow", "afdesk-pair"]
    private static let agUiTemplatePattern = #"^/api/ag-ui/[A-Za-z0-9_{}/-]+$"#

    public static func isValidAgUiTemplate(_ template: String) -> Bool {
        guard !template.contains(".."), !template.contains("//") else {
            return false
        }
        return template.range(of: agUiTemplatePattern, options: .regularExpression) != nil
    }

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
        let explicitURLString = tailscaleHost ?? queryMap["url"] ?? queryMap["host"] ?? lanHost

        guard let rawHost = explicitURLString, !rawHost.isEmpty else {
            throw PairingParseError.missingHost
        }

        let pairingCode = queryMap["code"]
        let bearerToken = queryMap["token"]

        if pairingCode == nil && bearerToken == nil {
            throw PairingParseError.missingCredential
        }

        let resolvedURL = try normalizeEndpointURL(rawHost, carriesBearerToken: bearerToken != nil)

        let scope = MobileScope(rawValue: queryMap["scope"] ?? "") ?? .standard
        let agUiTemplate = queryMap["agUiTemplate"] ?? "/api/ag-ui/bots/{botId}/stream"
        guard isValidAgUiTemplate(agUiTemplate) else {
            throw PairingParseError.invalidAgUiTemplate(agUiTemplate)
        }

        return PairingPayload(
            primaryURL: resolvedURL,
            tailscaleHost: tailscaleHost,
            lanHost: lanHost,
            pairingCode: pairingCode,
            bearerToken: bearerToken,
            environmentId: queryMap["env"],
            scope: scope,
            version: queryMap["version"],
            agUiStreamTemplate: agUiTemplate,
            expiresAt: queryMap["expiresAt"].flatMap(parseExpiresAt)
        )
    }

    static func parseExpiresAt(_ raw: String) -> Date? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if trimmed.allSatisfy({ $0.isASCII && $0.isNumber }) {
            guard let millis = Int64(trimmed) else { return nil }
            return Date(timeIntervalSince1970: TimeInterval(millis) / 1000)
        }
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let date = fractional.date(from: trimmed) {
            return date
        }
        return ISO8601DateFormatter().date(from: trimmed)
    }

    private static func normalizeEndpointURL(_ raw: String, carriesBearerToken: Bool) throws -> URL {
        let candidate: String
        if raw.contains("://") {
            candidate = raw
        } else {
            let (hostOnly, authority) = parseSchemeLessAuthority(raw)
            let scheme = TailscaleAddressClassifier.isTailscaleMagicDNS(hostOnly) ? "https" : "http"
            candidate = "\(scheme)://\(authority)"
        }

        guard let components = URLComponents(string: candidate),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = components.host,
              !host.isEmpty else {
            throw PairingParseError.invalidHostURL(raw)
        }

        if components.user != nil
            || components.password != nil
            || components.query != nil
            || components.percentEncodedQuery != nil
            || components.fragment != nil
            || components.percentEncodedFragment != nil {
            throw PairingParseError.invalidEndpointComponents(raw)
        }

        let transport = TailscaleAddressClassifier.classify(host: host)
        if transport == .external {
            throw PairingParseError.externalHostNotAllowed(host)
        }

        if transport == .tailscaleMagicDNS && scheme != "https" {
            throw PairingParseError.insecureSchemeRequiredHTTPS(raw)
        }

        if carriesBearerToken && transport != .loopback && scheme != "https" {
            throw PairingParseError.insecureSchemeRequiredHTTPS(raw)
        }

        guard let url = components.url else {
            throw PairingParseError.invalidHostURL(raw)
        }
        return url
    }

    private static func parseSchemeLessAuthority(_ raw: String) -> (host: String, authority: String) {
        if raw.hasPrefix("["), let closingBracket = raw.firstIndex(of: "]") {
            let hostStart = raw.index(after: raw.startIndex)
            let host = String(raw[hostStart..<closingBracket])
            return (host, raw)
        }
        let colonCount = raw.filter { $0 == ":" }.count
        if colonCount > 1 {
            return (raw, "[\(raw)]")
        }
        let hostOnly = raw.split(separator: ":").first.map(String.init) ?? raw
        return (hostOnly, raw)
    }

    /// Builds and validates an `agentflow://pair` URI from manual host and credential fields.
    /// An `afp_…` exchange code goes through the pairing exchange; a `cds_…` session token is stored as is.
    /// The granted scope always comes from the server, so the URI carries none.
    public static func buildManualPairingURI(
        host: String,
        credential: String,
        isBearerToken: Bool? = nil
    ) throws -> String {
        let trimmedHost = host.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedHost.isEmpty else {
            throw PairingParseError.missingHost
        }
        let trimmedCredential = credential.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedCredential.isEmpty else {
            throw PairingParseError.missingCredential
        }
        let treatAsToken = isBearerToken ?? trimmedCredential.hasPrefix("cds_")
        var components = URLComponents()
        components.scheme = "agentflow"
        components.host = "pair"
        components.queryItems = [
            URLQueryItem(name: "host", value: trimmedHost),
            URLQueryItem(name: treatAsToken ? "token" : "code", value: trimmedCredential)
        ]
        guard let uri = components.string else {
            throw PairingParseError.invalidURI
        }
        _ = try parse(uri)
        return uri
    }
}

public struct ServerHealth: Codable, Sendable, Equatable {
    public let ok: Bool
    public let name: String
    public let version: String
    public let uptimeSec: Double
    public let instanceId: String?
    public let hostMode: HostMode?

    public init(
        ok: Bool,
        name: String,
        version: String,
        uptimeSec: Double,
        instanceId: String? = nil,
        hostMode: HostMode? = nil
    ) {
        self.ok = ok
        self.name = name
        self.version = version
        self.uptimeSec = uptimeSec
        self.instanceId = instanceId
        self.hostMode = hostMode
    }
}

public enum FirstRunPairingPolicy {
    public static func shouldAutoPresent(
        hasLoadedProfiles: Bool,
        profilesIsEmpty: Bool,
        hasActiveProfile: Bool,
        hasEverRegistered: Bool,
        hasSkippedFirstRun: Bool,
        hasEvaluatedThisLaunch: Bool,
        hasPendingDeepLink: Bool,
        isPairingPresented: Bool
    ) -> Bool {
        hasLoadedProfiles
            && profilesIsEmpty
            && !hasActiveProfile
            && !hasEverRegistered
            && !hasSkippedFirstRun
            && !hasEvaluatedThisLaunch
            && !hasPendingDeepLink
            && !isPairingPresented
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
