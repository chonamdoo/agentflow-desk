import CoreFoundation
import Foundation

public struct SessionHtmlArtifactScope: Sendable, Equatable, Hashable {
    public let sessionId: String
    public let hostId: String?
    public let origin: String?
    public let hostEnvironmentId: String?
    public let authContextKey: String?
    public let pairedGeneration: UInt64
    public let scope: MobileScope?
    public let isAuthorized: Bool
    public let isOffline: Bool
    public let isAccessUnavailable: Bool
    public let isExpired: Bool

    public init(
        sessionId: String,
        hostId: String?,
        origin: String? = nil,
        hostEnvironmentId: String? = nil,
        authContextKey: String? = nil,
        pairedGeneration: UInt64 = 0,
        scope: MobileScope? = nil,
        isAuthorized: Bool = true,
        isOffline: Bool = false,
        isAccessUnavailable: Bool = false,
        isExpired: Bool = false
    ) {
        self.sessionId = sessionId
        self.hostId = hostId
        self.origin = origin
        self.hostEnvironmentId = hostEnvironmentId
        self.authContextKey = authContextKey
        self.pairedGeneration = pairedGeneration
        self.scope = scope
        self.isAuthorized = isAuthorized
        self.isOffline = isOffline
        self.isAccessUnavailable = isAccessUnavailable
        self.isExpired = isExpired
    }

    public var canLoad: Bool {
        !sessionId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && (hostId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false)
            && scope != nil
            && isAuthorized
            && !isOffline
            && !isAccessUnavailable
            && !isExpired
    }

    public var identityKey: String {
        [
            sessionId,
            hostId ?? "",
            origin ?? "",
            hostEnvironmentId ?? "",
            authContextKey ?? "",
            String(pairedGeneration),
            scope?.rawValue ?? "",
            isAuthorized ? "1" : "0",
            isOffline ? "1" : "0",
            isAccessUnavailable ? "1" : "0",
            isExpired ? "1" : "0"
        ].joined(separator: "\u{1F}")
    }
}

public enum SessionHtmlArtifactPreviewError: Error, Sendable, Equatable {
    case tooLarge
    case unauthorized
    case forbidden(code: String?)
    case notFound
    case conflict(code: String?)
    case invalidPayload
    case identityMismatch
    case failed(statusCode: Int?, message: String)

    public var isRetryable: Bool {
        switch self {
        case .conflict, .failed:
            return true
        case .tooLarge, .unauthorized, .forbidden, .notFound, .invalidPayload, .identityMismatch:
            return false
        }
    }

    public var userMessageKo: String {
        switch self {
        case .tooLarge:
            return "파일이 커서 미리 볼 수 없어요. 결과 탭에서 원문을 받으세요."
        default:
            return "HTML 결과를 불러오지 못했어요."
        }
    }
}

public struct SessionHtmlArtifactPreview: Codable, Sendable, Equatable, Hashable {
    public let artifactId: String
    public let sessionId: String
    public let itemId: String
    public let title: String
    public let rawSource: String
    public let htmlPreview: BotHtmlResultPreview

    public init(
        artifactId: String,
        sessionId: String,
        itemId: String,
        title: String,
        rawSource: String,
        htmlPreview: BotHtmlResultPreview
    ) {
        self.artifactId = artifactId
        self.sessionId = sessionId
        self.itemId = itemId
        self.title = title
        self.rawSource = rawSource
        self.htmlPreview = htmlPreview
    }

    private static let allowedEnvelopeKeys: Set<String> = [
        "artifactId", "sessionId", "itemId", "title", "rawSource", "htmlPreview"
    ]
    private static let allowedPreviewKeys: Set<String> = [
        "schema", "supported", "nodes", "strippedCount", "truncated", "unsupportedReason"
    ]

    public static func decodeStrict(
        from data: Data,
        expectedArtifactId: String,
        expectedSessionId: String,
        expectedItemId: String
    ) throws -> SessionHtmlArtifactPreview {
        guard let root = try? JSONSerialization.jsonObject(with: data, options: []) as? [String: Any],
              Set(root.keys).isSubset(of: allowedEnvelopeKeys),
              let previewObj = root["htmlPreview"] as? [String: Any],
              Set(previewObj.keys).isSubset(of: allowedPreviewKeys),
              isStrictBool(previewObj["supported"]),
              isStrictNonNegativeInt(previewObj["strippedCount"]),
              previewObj["truncated"] == nil || isStrictBool(previewObj["truncated"]),
              let nodesArray = previewObj["nodes"] as? [Any],
              nodesArray.allSatisfy(isValidNodeObject(_:)) else {
            throw SessionHtmlArtifactPreviewError.invalidPayload
        }

        let decoded: SessionHtmlArtifactPreview
        do {
            decoded = try JSONDecoder().decode(SessionHtmlArtifactPreview.self, from: data)
        } catch {
            throw SessionHtmlArtifactPreviewError.invalidPayload
        }

        return try SessionHtmlArtifactPolicy.validatePreviewPayload(
            decoded,
            expectedArtifactId: expectedArtifactId,
            expectedSessionId: expectedSessionId,
            expectedItemId: expectedItemId
        )
    }

    private static func isStrictBool(_ value: Any?) -> Bool {
        guard let number = value as? NSNumber else { return false }
        return CFGetTypeID(number) == CFBooleanGetTypeID()
    }

    private static func isStrictInt(_ value: Any?) -> Bool {
        guard let number = value as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID() else {
            return false
        }
        let type = String(cString: number.objCType)
        return ["c", "i", "s", "l", "q", "C", "I", "S", "L", "Q"].contains(type)
    }

    private static func isStrictNonNegativeInt(_ value: Any?) -> Bool {
        guard isStrictInt(value), let number = value as? NSNumber else { return false }
        return number.intValue >= 0
    }

    private static func isStringArray(_ value: Any?) -> Bool {
        guard let items = value as? [Any] else { return false }
        return items.allSatisfy { $0 is String }
    }

    private static func isStringMatrix(_ value: Any?) -> Bool {
        guard let rows = value as? [Any] else { return false }
        return rows.allSatisfy { isStringArray($0) }
    }

    private static func isValidNodeObject(_ raw: Any) -> Bool {
        guard let node = raw as? [String: Any],
              let kind = node["kind"] as? String else {
            return false
        }
        let keys = Set(node.keys)
        switch kind {
        case "heading":
            return keys == ["kind", "level", "text"]
                && isStrictInt(node["level"])
                && (1...6).contains((node["level"] as? NSNumber)?.intValue ?? -1)
                && node["text"] is String
        case "paragraph", "quote", "code":
            return keys == ["kind", "text"] && node["text"] is String
        case "list":
            return keys == ["kind", "ordered", "items"]
                && isStrictBool(node["ordered"])
                && isStringArray(node["items"])
        case "table":
            let allowed: Set<String> = ["kind", "caption", "headers", "rows"]
            return keys.isSubset(of: allowed)
                && (node["caption"] == nil || node["caption"] is String)
                && isStringArray(node["headers"])
                && isStringMatrix(node["rows"])
        case "divider":
            return keys == ["kind"]
        default:
            return false
        }
    }
}

public enum SessionHtmlArtifactPolicy {
    public static func isTurnResultId(_ id: String) -> Bool {
        guard id.hasPrefix("tres-") else { return false }
        return isLowerSha256Hex(String(id.dropFirst(5)))
    }

    public static func isLowerSha256Hex(_ raw: String?) -> Bool {
        guard let raw, raw.utf8.count == 64 else { return false }
        return raw.utf8.allSatisfy { byte in
            (0x30...0x39).contains(byte) || (0x61...0x66).contains(byte)
        }
    }

    public static func isAttributedHtmlTurnArtifact(
        _ artifact: SessionArtifact,
        sessionId: String,
        threadId: String? = nil
    ) -> Bool {
        guard !sessionId.isEmpty,
              isTurnResultId(artifact.id),
              artifact.kind == "file",
              !artifact.isExecutable,
              artifact.sessionId == sessionId,
              let artifactThreadId = artifact.threadId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !artifactThreadId.isEmpty,
              let itemId = artifact.itemId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !itemId.isEmpty,
              SessionArtifactPreviewDecoder.normalizedMediaType(artifact.mediaType) == "text/html",
              isLowerSha256Hex(artifact.sha256) else {
            return false
        }
        if let expectedThreadId = threadId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !expectedThreadId.isEmpty {
            return artifactThreadId == expectedThreadId
        }
        return true
    }

    public static func groupByItem(
        _ artifacts: [SessionArtifact],
        sessionId: String,
        threadId: String? = nil
    ) -> [String: [SessionArtifact]] {
        guard !sessionId.isEmpty, !artifacts.isEmpty else { return [:] }
        var grouped: [String: [SessionArtifact]] = [:]
        for artifact in artifacts {
            guard isAttributedHtmlTurnArtifact(artifact, sessionId: sessionId, threadId: threadId),
                  let itemId = artifact.itemId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !itemId.isEmpty else {
                continue
            }
            grouped[itemId, default: []].append(artifact)
        }
        return grouped
    }

    public static func attributedArtifacts(
        for message: ProjectSessionMessage,
        in grouped: [String: [SessionArtifact]],
        sessionId: String,
        activeTurnId: String? = nil
    ) -> [SessionArtifact] {
        guard message.role == .assistant,
              !message.isError,
              message.turnState.isSent else {
            return []
        }
        if let activeTurnId,
           !activeTurnId.isEmpty,
           message.turnId == activeTurnId {
            return []
        }
        guard let candidates = grouped[message.id], !candidates.isEmpty else {
            return []
        }
        return candidates.filter { artifact in
            isAttributedHtmlTurnArtifact(
                artifact,
                sessionId: sessionId,
                threadId: message.threadId
            ) && artifact.itemId?.trimmingCharacters(in: .whitespacesAndNewlines) == message.id
        }
    }

    public static func validatePreviewPayload(
        _ preview: SessionHtmlArtifactPreview,
        expectedArtifactId: String,
        expectedSessionId: String,
        expectedItemId: String
    ) throws -> SessionHtmlArtifactPreview {
        guard preview.artifactId == expectedArtifactId,
              preview.sessionId == expectedSessionId,
              preview.itemId == expectedItemId else {
            throw SessionHtmlArtifactPreviewError.identityMismatch
        }
        guard preview.htmlPreview.isValidSchema,
              preview.htmlPreview.strippedCount >= 0 else {
            throw SessionHtmlArtifactPreviewError.invalidPayload
        }
        for node in preview.htmlPreview.nodes {
            if case .heading(let level, _) = node, !(1...6).contains(level) {
                throw SessionHtmlArtifactPreviewError.invalidPayload
            }
        }
        return preview
    }
}
