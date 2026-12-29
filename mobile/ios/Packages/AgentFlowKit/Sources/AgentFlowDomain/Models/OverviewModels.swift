import Foundation

public enum SessionFlowStepState: String, Sendable, Equatable, Hashable, Codable {
    case pending
    case active
    case waitingForHuman
    case failed
    case done

    public static func fromWire(_ raw: String?) -> SessionFlowStepState {
        let normalized = raw?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased() ?? ""
        switch normalized {
        case "active", "running", "in_progress", "inprogress":
            return .active
        case "waiting", "waiting_human", "waitinghuman", "waiting_for_human", "waitingforhuman", "needs_you", "needsyou", "blocked":
            return .waitingForHuman
        case "failed", "error", "aborted":
            return .failed
        case "done", "completed", "verified_done", "verifieddone", "succeeded":
            return .done
        default:
            return .pending
        }
    }

    public var labelKo: String {
        switch self {
        case .pending: return "대기"
        case .active: return "진행 중"
        case .waitingForHuman: return "확인 기다림"
        case .failed: return "실패"
        case .done: return "완료"
        }
    }
}

public struct SessionFlowStep: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String
    public let owner: String
    public let state: SessionFlowStepState
    public let detail: String?

    public init(
        id: String,
        title: String,
        owner: String,
        state: SessionFlowStepState,
        detail: String? = nil
    ) {
        self.id = id
        self.title = title
        self.owner = owner
        self.state = state
        self.detail = detail
    }
}

public struct SessionFlowSnapshot: Sendable, Equatable, Hashable {
    public let sessionId: String
    public let title: String?
    public let steps: [SessionFlowStep]

    public var shouldDisplay: Bool {
        steps.count >= 2
    }

    public init(sessionId: String, title: String? = nil, steps: [SessionFlowStep]) {
        self.sessionId = sessionId
        self.title = title
        self.steps = steps
    }

    public static func empty(sessionId: String) -> SessionFlowSnapshot {
        SessionFlowSnapshot(sessionId: sessionId, title: nil, steps: [])
    }
}

public struct SessionArtifact: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let kind: String
    public let name: String
    public let mediaType: String
    public let path: String
    public let sizeBytes: Int64
    public let sha256: String?
    public let projectId: String?
    public let sessionId: String?
    public let threadId: String?
    public let itemId: String?
    public let createdAt: String
    public let isExecutable: Bool

    public var sizeLabel: String {
        OverviewSummary.formatByteSize(sizeBytes)
    }

    public var kindIcon: String {
        let lowerType = mediaType.lowercased()
        let lowerKind = kind.lowercased()
        if isExecutable { return "terminal" }
        if lowerType.hasPrefix("image/") || lowerKind.contains("image") || lowerKind.contains("screenshot") {
            return "photo"
        }
        if lowerType.hasPrefix("video/") || lowerKind.contains("video") {
            return "film"
        }
        if lowerType.hasPrefix("audio/") || lowerKind.contains("audio") {
            return "waveform"
        }
        if lowerType.contains("pdf") {
            return "doc.richtext"
        }
        if lowerType.contains("json") || lowerKind.contains("diff") || lowerKind.contains("patch") {
            return "chevron.left.forwardslash.chevron.right"
        }
        return "doc"
    }

    public init(
        id: String,
        kind: String,
        name: String,
        mediaType: String,
        path: String,
        sizeBytes: Int64,
        sha256: String? = nil,
        projectId: String? = nil,
        sessionId: String? = nil,
        threadId: String? = nil,
        itemId: String? = nil,
        createdAt: String,
        isExecutable: Bool = false
    ) {
        self.id = id
        self.kind = kind
        self.name = name
        self.mediaType = mediaType
        self.path = path
        self.sizeBytes = sizeBytes
        self.sha256 = sha256
        self.projectId = projectId
        self.sessionId = sessionId
        self.threadId = threadId
        self.itemId = itemId
        self.createdAt = createdAt
        self.isExecutable = isExecutable
    }
}

public enum SessionArtifactPreviewContent: Sendable, Equatable {
    case text(String, isTruncated: Bool)
    case binary(byteCount: Int)
}

public enum SessionArtifactPreviewError: Error, Equatable, Sendable {
    case tooLarge(messageKo: String)
}

public enum SessionArtifactPreviewDecoder {
    public static let maxPreviewBytes = 65_536
    public static let maxTextDownloadBytes: Int64 = 256 * 1024
    public static let maxImageDownloadBytes: Int64 = 5 * 1024 * 1024

    public static func normalizedMediaType(_ raw: String) -> String {
        let base = raw.split(separator: ";", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? raw
        return base.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    }

    public static func isImageMediaType(_ mediaType: String) -> Bool {
        normalizedMediaType(mediaType).hasPrefix("image/")
    }

    public static func downloadSizeLimit(for mediaType: String) -> Int64 {
        isImageMediaType(mediaType) ? maxImageDownloadBytes : maxTextDownloadBytes
    }

    public static func sizeLimitRejectionMessage(byteCount: Int64, mediaType: String) -> String? {
        let isImage = isImageMediaType(mediaType)
        let limit = isImage ? maxImageDownloadBytes : maxTextDownloadBytes
        guard byteCount > limit else { return nil }
        let limitLabel = OverviewSummary.formatByteSize(limit)
        if isImage {
            return "이미지가 너무 커서 미리보기를 불러오지 못했어요 (최대 \(limitLabel))."
        }
        return "파일이 너무 커서 미리보기를 불러오지 못했어요 (최대 \(limitLabel))."
    }

    public static func validateAndDecode(
        data: Data,
        declaredMediaType: String,
        headerMediaType: String? = nil
    ) throws -> SessionArtifactPreviewContent {
        let normalizedHeader = headerMediaType.map(normalizedMediaType) ?? ""
        let normalizedDeclared = normalizedMediaType(declaredMediaType)
        let effectiveMediaType = normalizedHeader.isEmpty ? declaredMediaType : (headerMediaType ?? declaredMediaType)
        let byteCount = Int64(data.count)
        if let rejection = sizeLimitRejectionMessage(byteCount: byteCount, mediaType: effectiveMediaType) {
            throw SessionArtifactPreviewError.tooLarge(messageKo: rejection)
        }
        let declaredIsSpecificText = !normalizedDeclared.isEmpty
            && normalizedDeclared != "application/octet-stream"
            && !isImageMediaType(normalizedDeclared)
        if declaredIsSpecificText,
           let rejection = sizeLimitRejectionMessage(byteCount: byteCount, mediaType: declaredMediaType) {
            throw SessionArtifactPreviewError.tooLarge(messageKo: rejection)
        }
        return decode(data: data, mediaType: effectiveMediaType)
    }

    public static func decode(data: Data, mediaType: String) -> SessionArtifactPreviewContent {
        if data.isEmpty {
            return .text("", isTruncated: false)
        }
        let lowerType = normalizedMediaType(mediaType)
        let isKnownBinary = lowerType.hasPrefix("image/")
            || lowerType.hasPrefix("video/")
            || lowerType.hasPrefix("audio/")
            || lowerType == "application/pdf"
            || lowerType == "application/zip"
            || lowerType == "application/gzip"
            || lowerType == "application/x-mach-binary"
            || lowerType == "application/x-executable"
            || lowerType == "application/x-dosexec"
            || lowerType == "application/wasm"
        if isKnownBinary {
            return .binary(byteCount: data.count)
        }
        let isTruncated = data.count > maxPreviewBytes
        let prefix = data.prefix(maxPreviewBytes)
        if prefix.contains(0) {
            return .binary(byteCount: data.count)
        }
        if let decoded = String(data: prefix, encoding: .utf8) {
            return .text(decoded, isTruncated: isTruncated)
        }
        if isTruncated {
            let maxTrim = min(3, prefix.count)
            for trim in 1...maxTrim {
                let candidate = prefix.dropLast(trim)
                if let decoded = String(data: candidate, encoding: .utf8) {
                    return .text(decoded, isTruncated: true)
                }
            }
        }
        return .binary(byteCount: data.count)
    }
}

public struct SessionGitHubIssueSummary: Identifiable, Sendable, Equatable, Hashable {
    public let number: Int
    public let url: String?
    public let title: String?

    public var id: Int { number }

    public init(number: Int, url: String? = nil, title: String? = nil) {
        self.number = number
        self.url = url
        self.title = title
    }
}

public enum OverviewSummary {
    public static func shouldShowFlow(stepsCount: Int) -> Bool {
        stepsCount >= 2
    }

    public static func workItemsCounts(_ items: [SessionWorkItem]) -> (done: Int, total: Int) {
        let activeItems = items.filter { $0.status != .droppedByUser }
        let done = activeItems.filter { $0.status == .verifiedDone }.count
        return (done: done, total: activeItems.count)
    }

    public static func workItemsTrailing(done: Int, total: Int) -> String {
        "\(done)/\(total)"
    }

    public static func diffTotals(_ files: [DiffFile]) -> (additions: Int, deletions: Int) {
        let additions = files.reduce(0) { $0 + max(0, $1.additions) }
        let deletions = files.reduce(0) { $0 + max(0, $1.deletions) }
        return (additions: additions, deletions: deletions)
    }

    public static func diffTrailing(additions: Int, deletions: Int) -> String {
        "+\(additions) −\(deletions)"
    }

    public static func artifactsTrailing(count: Int) -> String {
        "\(max(0, count))"
    }

    public static func githubTrailing(count: Int) -> String {
        "\(max(0, count))"
    }

    public static func liveSurfaceTrailing(deviceName: String?) -> String {
        let trimmed = deviceName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? "기기 보기" : trimmed
    }

    public static func safeOpenURL(_ raw: String?) -> URL? {
        safeOpenURL(raw, allowLoopback: false)
    }

    static func safeOpenURL(_ raw: String?, allowLoopback: Bool) -> URL? {
        guard let raw,
              !raw.isEmpty,
              !raw.unicodeScalars.contains(where: {
                  CharacterSet.controlCharacters.contains($0) || CharacterSet.whitespacesAndNewlines.contains($0)
              }),
              let url = URL(string: raw),
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              components.percentEncodedUser == nil,
              components.percentEncodedPassword == nil,
              let host = components.host,
              !host.isEmpty,
              !host.contains("%"),
              let percentEncodedHost = components.percentEncodedHost,
              !percentEncodedHost.contains("%") else {
            return nil
        }
        if !allowLoopback && HostResourcesFormatter.isLoopbackHost(host) {
            return nil
        }
        return url
    }

    public static func formatByteSize(_ sizeBytes: Int64) -> String {
        let safe = max(0, sizeBytes)
        if safe < 1024 {
            return "\(safe) B"
        }
        let kb = Double(safe) / 1024.0
        if kb < 1024.0 {
            return kb < 10 ? String(format: "%.1f KB", kb) : "\(Int(kb.rounded())) KB"
        }
        let mb = kb / 1024.0
        if mb < 1024.0 {
            return String(format: "%.1f MB", mb)
        }
        let gb = mb / 1024.0
        return String(format: "%.1f GB", gb)
    }
}
