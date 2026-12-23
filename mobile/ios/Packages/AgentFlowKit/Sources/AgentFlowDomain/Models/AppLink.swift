import Foundation

public struct AppLink: Sendable, Equatable {
    public enum Target: Sendable, Equatable {
        case approval(id: String)
        case bot(id: String)
        case session(id: String, projectName: String)
        case workTask(projectId: String, sessionId: String)
        case room(id: String)
        case notifications
    }

    public let target: Target
    public let hostId: String?
    public let environmentId: String?
    public let deviceId: String?

    public init(target: Target, hostId: String? = nil, environmentId: String? = nil, deviceId: String? = nil) {
        self.target = target
        self.hostId = hostId
        self.environmentId = environmentId
        self.deviceId = deviceId
    }

    public static func isPairing(_ url: URL) -> Bool {
        switch url.scheme?.lowercased() {
        case "afdesk-pair": true
        case "agentflow": url.host?.lowercased() == "pair" || url.path.lowercased() == "/pair"
        default: false
        }
    }

    public static func parse(_ url: URL) -> AppLink? {
        guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "agentflow" else {
            return nil
        }
        components.percentEncodedQuery = components.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%20")
        let query = (components.queryItems ?? []).reduce(into: [String: String]()) { $0[$1.name] = $1.value ?? "" }
        let target: Target
        switch components.host?.lowercased() {
        case "approval":
            guard let id = cleanId(query["approvalId"]) ?? query["cardId"].flatMap(approvalId(fromCardId:)) else { return nil }
            target = .approval(id: id)
        case "bot":
            guard let id = cleanId(query["botId"]) else { return nil }
            target = .bot(id: id)
        case "session":
            guard let id = cleanId(query["sessionId"]) else { return nil }
            target = .session(id: id, projectName: displayLabel(query["projectName"]))
        case "room":
            guard let id = cleanId(query["roomId"]) else { return nil }
            target = .room(id: id)
        case "notifications":
            target = .notifications
        default:
            return nil
        }
        var expected: [String: String] = [:]
        for key in ["hostId", "environmentId", "deviceId"] {
            guard let raw = query[key] else { continue }
            let id = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !id.isEmpty else { return nil }
            expected[key] = id
        }
        return AppLink(
            target: target,
            hostId: expected["hostId"],
            environmentId: expected["environmentId"],
            deviceId: expected["deviceId"]
        )
    }

    public static func approvalNotification(identifier: String, userInfo: [AnyHashable: Any]) -> AppLink? {
        let localPrefix = localApprovalIdentifier("")
        let id = (userInfo["cardId"] as? String).flatMap(approvalId(fromCardId:))
            ?? (identifier.hasPrefix(localPrefix) ? cleanId(String(identifier.dropFirst(localPrefix.count))) : nil)
        return id.map { AppLink(target: .approval(id: $0)) }
    }

    public static func workRequestNotification(identifier: String, userInfo: [AnyHashable: Any]) -> AppLink? {
        guard identifier.hasPrefix(workRequestIdentifier("")), let sessionId = cleanId(userInfo["sessionId"] as? String) else {
            return nil
        }
        return AppLink(target: .workTask(projectId: cleanId(userInfo["projectId"] as? String) ?? "", sessionId: sessionId))
    }

    public static func workRequestIdentifier(_ requestId: String) -> String {
        "work-request-\(requestId)"
    }

    public static func localApprovalIdentifier(_ approvalId: String) -> String {
        "approval-\(approvalId)"
    }

    public func isAddressed(to profile: RemoteHostProfile, deviceId currentDeviceId: String?) -> Bool {
        if let hostId, hostId != profile.id { return false }
        if let environmentId, environmentId != profile.environmentId { return false }
        if let deviceId, deviceId != currentDeviceId { return false }
        return true
    }

    private static func approvalId(fromCardId cardId: String) -> String? {
        guard cardId.hasPrefix("apr:") else { return nil }
        return cleanId(String(cardId.dropFirst(4)))
    }

    private static func cleanId(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              (1...256).contains(trimmed.count),
              !trimmed.contains(".."),
              !trimmed.contains(where: { $0 == "/" || $0 == "\\" }),
              trimmed.rangeOfCharacter(from: .controlCharacters) == nil else {
            return nil
        }
        return trimmed
    }

    private static func displayLabel(_ raw: String?) -> String {
        let visible = (raw ?? "").components(separatedBy: .controlCharacters).joined(separator: " ")
        return String(visible.trimmingCharacters(in: .whitespacesAndNewlines).prefix(120))
    }
}
