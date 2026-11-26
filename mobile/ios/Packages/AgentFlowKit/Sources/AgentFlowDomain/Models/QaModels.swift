import Foundation

public enum QaPlatform: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case android = "android"
    case ios = "ios"

    public var displayName: String {
        switch self {
        case .android: return "Android"
        case .ios: return "iOS"
        }
    }

    public var symbolName: String {
        switch self {
        case .android: return "smartphone"
        case .ios: return "iphone"
        }
    }
}

public enum QaRequestState: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case draft = "draft"
    case approved = "approved"
    case closed = "closed"

    public var labelKo: String {
        switch self {
        case .draft: return "초안"
        case .approved: return "승인됨"
        case .closed: return "종료됨"
        }
    }
}

public enum QaJobState: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case queued = "queued"
    case leased = "leased"
    case running = "running"
    case reported = "reported"
    case unknown = "unknown"
    case cancelled = "cancelled"

    public var labelKo: String {
        switch self {
        case .queued: return "대기"
        case .leased: return "임대됨"
        case .running: return "실행 중"
        case .reported: return "보고됨"
        case .unknown: return "실행 미확인"
        case .cancelled: return "취소 완료"
        }
    }
}

public enum QaJobCause: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case initial = "initial"
    case humanRerun = "human_rerun"
}

public enum QaVerdict: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case pass = "PASS"
    case fail = "FAIL"
    case blocked = "BLOCKED"
    case unknown = "unknown"

    public var overallStatus: QaOverallStatus {
        switch self {
        case .pass: return .pass
        case .fail: return .fail
        case .blocked: return .blocked
        case .unknown: return .unknown
        }
    }
}

public enum QaOverallStatus: String, CaseIterable, Sendable, Equatable, Hashable {
    case pass = "PASS"
    case fail = "FAIL"
    case blocked = "BLOCKED"
    case unknown = "unknown"
    case queued = "queued"

    public var labelKo: String {
        switch self {
        case .pass: return "통과"
        case .fail: return "실패"
        case .blocked: return "판정 못 함"
        case .unknown: return "실행 미확인"
        case .queued: return "대기"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .pass: return .done
        case .fail: return .failed
        case .blocked: return .refusal
        case .unknown, .queued: return .idle
        }
    }

    /// `"실행 미확인"` is not a verdict and renders unfilled with a dashed border.
    public var isOpenVerdict: Bool {
        self == .unknown
    }
}

public struct QaArtifact: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let artifactId: String
    public let kind: String
    public let relPath: String
    public let sha256: String
    public let bytes: Int

    public var id: String { artifactId }

    public var isImage: Bool {
        let lower = artifactId.lowercased()
        return lower.hasSuffix(".png")
            || lower.hasSuffix(".jpg")
            || lower.hasSuffix(".jpeg")
            || lower.hasSuffix(".webp")
            || kind.lowercased().contains("screenshot")
    }

    public var shaPrefix: String {
        String(sha256.prefix(12))
    }

    public init(artifactId: String, kind: String, relPath: String, sha256: String, bytes: Int) {
        self.artifactId = artifactId
        self.kind = kind
        self.relPath = relPath
        self.sha256 = sha256
        self.bytes = bytes
    }
}

public struct QaTestResult: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let status: QaVerdict
    public let message: String?
    public let durationMs: Int?

    public init(id: String, status: QaVerdict, message: String? = nil, durationMs: Int? = nil) {
        self.id = id
        self.status = status
        self.message = message
        self.durationMs = durationMs
    }
}

/// Build-bound QA result. `isAfRunDone` is strictly `false` (§8.1).
public struct QaJobResult: Codable, Sendable, Equatable, Hashable {
    public let status: QaVerdict
    public let code: String?
    public let builtCommitSha: String
    public let artifactSha256: String?
    public let installedSha256: String?
    public let appQaRunId: String?
    public let deviceId: String?
    public let deviceName: String?
    public let osVersion: String?
    public let requiredTestIds: [String]
    public let tests: [QaTestResult]
    public let failedStep: String?
    public let resultSha256: String
    public let isAfRunDone: Bool

    public var isBinaryBindingMatched: Bool {
        guard let artifact = artifactSha256, let installed = installedSha256 else {
            return false
        }
        return !artifact.isEmpty && artifact.lowercased() == installed.lowercased()
    }

    public init(
        status: QaVerdict,
        code: String? = nil,
        builtCommitSha: String,
        artifactSha256: String? = nil,
        installedSha256: String? = nil,
        appQaRunId: String? = nil,
        deviceId: String? = nil,
        deviceName: String? = nil,
        osVersion: String? = nil,
        requiredTestIds: [String],
        tests: [QaTestResult],
        failedStep: String? = nil,
        resultSha256: String
    ) {
        self.status = status
        self.code = code
        self.builtCommitSha = builtCommitSha
        self.artifactSha256 = artifactSha256
        self.installedSha256 = installedSha256
        self.appQaRunId = appQaRunId
        self.deviceId = deviceId
        self.deviceName = deviceName
        self.osVersion = osVersion
        self.requiredTestIds = requiredTestIds
        self.tests = tests
        self.failedStep = failedStep
        self.resultSha256 = resultSha256
        self.isAfRunDone = false
    }
}

/// Single platform execution attempt within a QA request. `isAfRunDone` is strictly `false`.
public struct QaAttempt: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let requestId: String
    public let platform: QaPlatform
    public let attempt: Int
    public let state: QaJobState
    public let cause: QaJobCause
    public let cancelRequestedAt: Date?
    public let result: QaJobResult?
    public let artifacts: [QaArtifact]
    public let isAfRunDone: Bool

    public var id: String { "\(requestId):\(platform.rawValue):\(attempt)" }

    public var isCancelInFlight: Bool {
        cancelRequestedAt != nil && (state == .running || state == .unknown)
    }

    public func cancelStatusLabelKo(nodeOnline: Bool) -> String? {
        guard isCancelInFlight else { return nil }
        return nodeOnline ? "취소 요청됨" : "취소 요청됨 · 노드 오프라인"
    }

    public var effectiveStatus: QaOverallStatus {
        switch state {
        case .reported:
            return result?.status.overallStatus ?? .unknown
        case .unknown:
            return .unknown
        case .cancelled:
            return .blocked
        case .queued, .leased, .running:
            return .queued
        }
    }

    public init(
        requestId: String,
        platform: QaPlatform,
        attempt: Int,
        state: QaJobState,
        cause: QaJobCause = .initial,
        cancelRequestedAt: Date? = nil,
        result: QaJobResult? = nil,
        artifacts: [QaArtifact] = []
    ) {
        self.requestId = requestId
        self.platform = platform
        self.attempt = attempt
        self.state = state
        self.cause = cause
        self.cancelRequestedAt = cancelRequestedAt
        self.result = result
        self.artifacts = artifacts
        self.isAfRunDone = false
    }
}

/// Persisted QA request tied to a core `afRun` and PR commit SHA. `isAfRunDone` is strictly `false`.
public struct QaRequest: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let requestId: String
    public let projectId: String
    public let afRun: String
    public let cardKey: String
    public let afRequestId: String?
    public let commitSha: String
    public let suiteId: String
    public let suiteVersion: String
    public let requiredPlatforms: [QaPlatform]
    public let payloadSha256: String
    public let state: QaRequestState
    public let approvedBy: String?
    public let approvedAt: Date?
    public let attempts: [QaAttempt]
    public let isAfRunDone: Bool

    public var id: String { requestId }

    public var shortCommitSha: String { String(commitSha.prefix(7)) }
    public var shortPayloadSha: String { String(payloadSha256.prefix(12)) }

    public init(
        requestId: String,
        projectId: String,
        afRun: String,
        cardKey: String,
        afRequestId: String? = nil,
        commitSha: String,
        suiteId: String,
        suiteVersion: String,
        requiredPlatforms: [QaPlatform],
        payloadSha256: String,
        state: QaRequestState,
        approvedBy: String? = nil,
        approvedAt: Date? = nil,
        attempts: [QaAttempt] = []
    ) {
        self.requestId = requestId
        self.projectId = projectId
        self.afRun = afRun
        self.cardKey = cardKey
        self.afRequestId = afRequestId
        self.commitSha = commitSha
        self.suiteId = suiteId
        self.suiteVersion = suiteVersion
        self.requiredPlatforms = requiredPlatforms
        self.payloadSha256 = payloadSha256
        self.state = state
        self.approvedBy = approvedBy
        self.approvedAt = approvedAt
        self.attempts = attempts
        self.isAfRunDone = false
    }

    public func attempts(for platform: QaPlatform) -> [QaAttempt] {
        attempts
            .filter { $0.platform == platform }
            .sorted { $0.attempt < $1.attempt }
    }

    public func latestAttempt(for platform: QaPlatform) -> QaAttempt? {
        attempts(for: platform).last
    }

    public func attempt(for platform: QaPlatform, number: Int) -> QaAttempt? {
        attempts.first { $0.platform == platform && $0.attempt == number }
    }

    /// Returns only artifacts bound to `(requestId, platform, attempt)` so attempts never mix.
    public func artifacts(for platform: QaPlatform, attempt number: Int) -> [QaArtifact] {
        guard let target = attempt(for: platform, number: number), target.requestId == requestId else {
            return []
        }
        return target.artifacts
    }

    public var overallVerdict: QaOverallStatus {
        QaVerdictAggregator.compute(requiredPlatforms: requiredPlatforms, attempts: attempts)
    }

    public func replacing(attempt updated: QaAttempt) -> QaRequest {
        var nextAttempts = attempts
        if let idx = nextAttempts.firstIndex(where: { $0.platform == updated.platform && $0.attempt == updated.attempt }) {
            nextAttempts[idx] = updated
        } else {
            nextAttempts.append(updated)
        }
        return QaRequest(
            requestId: requestId,
            projectId: projectId,
            afRun: afRun,
            cardKey: cardKey,
            afRequestId: afRequestId,
            commitSha: commitSha,
            suiteId: suiteId,
            suiteVersion: suiteVersion,
            requiredPlatforms: requiredPlatforms,
            payloadSha256: payloadSha256,
            state: state,
            approvedBy: approvedBy,
            approvedAt: approvedAt,
            attempts: nextAttempts
        )
    }
}

/// Overall QA verdict aggregation matching `cloud-desk-final.md` §8.8.
public enum QaVerdictAggregator {
    public static func compute(requiredPlatforms: [QaPlatform], attempts: [QaAttempt]) -> QaOverallStatus {
        guard !requiredPlatforms.isEmpty else { return .blocked }
        let statuses: [QaOverallStatus] = requiredPlatforms.map { platform in
            let latest = attempts
                .filter { $0.platform == platform }
                .max { $0.attempt < $1.attempt }
            guard let latest else { return .queued }
            return latest.effectiveStatus
        }
        if statuses.allSatisfy({ $0 == .pass }) {
            return .pass
        }
        if statuses.contains(.fail) {
            return .fail
        }
        if statuses.contains(.blocked) {
            return .blocked
        }
        if statuses.contains(.unknown) {
            return .unknown
        }
        return .queued
    }
}

/// Real-device checks that Simulator/AVD runs can never auto-pass (§8.9).
public struct RealDeviceManualCheck: Identifiable, Sendable, Equatable, Hashable {
    public enum Kind: String, CaseIterable, Sendable, Equatable, Hashable {
        case biometricAuth
        case devicePin
        case realPushDelivery

        public var titleKo: String {
            switch self {
            case .biometricAuth: return "생체 인증 (Face ID)"
            case .devicePin: return "기기 PIN 확인"
            case .realPushDelivery: return "실제 푸시 수신"
            }
        }
    }

    public static let manualRequiredBannerText = "실기기 확인 필요 (자동 판정 없음)"

    public let id: String
    public let kind: Kind
    public let titleKo: String
    public let statusLabelKo: String
    public let isAutoPassed: Bool

    public init(kind: Kind) {
        self.id = kind.rawValue
        self.kind = kind
        self.titleKo = kind.titleKo
        self.statusLabelKo = Self.manualRequiredBannerText
        self.isAutoPassed = false
    }

    public static func evaluateFromSimulatorAttempts(_ attempts: [QaAttempt]) -> [RealDeviceManualCheck] {
        _ = attempts
        return Kind.allCases.map(RealDeviceManualCheck.init(kind:))
    }
}

/// Exact mobile resume target anchored to `(afRun, requestId, platform, attempt)` (§8.8).
public struct QaResumeAnchor: Codable, Sendable, Equatable, Hashable {
    public let afRun: String
    public let requestId: String
    public let platform: QaPlatform?
    public let attempt: Int?

    public init(afRun: String, requestId: String, platform: QaPlatform? = nil, attempt: Int? = nil) {
        self.afRun = afRun
        self.requestId = requestId
        self.platform = platform
        self.attempt = attempt
    }
}

/// Parsed `qa.result` remote push notification payload.
public struct QaPushNotificationPayload: Sendable, Equatable, Hashable {
    public let kind: String
    public let afRun: String
    public let requestId: String
    public let platform: QaPlatform
    public let attempt: Int?
    public let status: QaVerdict
    public let failedStep: String?
    public let evidencePath: String

    public init(
        kind: String = "qa.result",
        afRun: String,
        requestId: String,
        platform: QaPlatform,
        attempt: Int? = nil,
        status: QaVerdict,
        failedStep: String? = nil,
        evidencePath: String
    ) {
        self.kind = kind
        self.afRun = afRun
        self.requestId = requestId
        self.platform = platform
        self.attempt = attempt
        self.status = status
        self.failedStep = failedStep
        self.evidencePath = evidencePath
    }

    public var isNotifiable: Bool {
        status == .fail || status == .blocked || status == .unknown
    }

    public var resumeAnchor: QaResumeAnchor {
        QaResumeAnchor(afRun: afRun, requestId: requestId, platform: platform, attempt: attempt)
    }

    public static func parse(userInfo: [AnyHashable: Any]) -> QaPushNotificationPayload? {
        let source: [AnyHashable: Any]
        if let nested = userInfo["data"] as? [AnyHashable: Any] {
            source = nested
        } else {
            source = userInfo
        }
        guard let kind = source["kind"] as? String, kind == "qa.result",
              let afRun = source["afRun"] as? String, !afRun.isEmpty,
              let requestId = source["requestId"] as? String, !requestId.isEmpty,
              let rawPlatform = source["platform"] as? String,
              let platform = QaPlatform(rawValue: rawPlatform),
              let rawStatus = source["status"] as? String,
              let status = QaVerdict(rawValue: rawStatus),
              let evidencePath = source["evidencePath"] as? String, !evidencePath.isEmpty else {
            return nil
        }

        let failedStep = source["failedStep"] as? String
        let explicitAttempt = (source["attempt"] as? Int) ?? (source["attempt"] as? String).flatMap(Int.init)
        let pathAttempt = parseAttempt(fromEvidencePath: evidencePath)
        let cardAttempt = (userInfo["cardId"] as? String).flatMap(parseAttempt(fromCardId:))

        return QaPushNotificationPayload(
            kind: kind,
            afRun: afRun,
            requestId: requestId,
            platform: platform,
            attempt: explicitAttempt ?? pathAttempt ?? cardAttempt,
            status: status,
            failedStep: failedStep,
            evidencePath: evidencePath
        )
    }

    public static func parseDeepLink(_ url: URL) -> QaResumeAnchor? {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            return nil
        }
        let scheme = components.scheme?.lowercased()
        let host = components.host?.lowercased() ?? ""
        let path = components.path
        let query: [String: String] = (components.queryItems ?? []).reduce(into: [:]) { acc, item in
            if let value = item.value, !value.isEmpty { acc[item.name] = value }
        }
        guard scheme == "agentflow", host == "qa" || path.hasPrefix("/qa") else {
            return nil
        }
        let pathSegments = path.split(separator: "/").map(String.init)
        let requestId = query["requestId"] ?? pathSegments.last(where: { $0 != "qa" && $0 != "requests" })
        guard let requestId, !requestId.isEmpty else { return nil }
        let afRun = query["afRun"] ?? ""
        let platform = query["platform"].flatMap(QaPlatform.init(rawValue:))
        let attempt = query["attempt"].flatMap(Int.init)
        return QaResumeAnchor(afRun: afRun, requestId: requestId, platform: platform, attempt: attempt)
    }

    private static func parseAttempt(fromEvidencePath path: String) -> Int? {
        guard let components = URLComponents(string: path),
              let raw = components.queryItems?.first(where: { $0.name == "attempt" })?.value,
              let value = Int(raw), value > 0 else {
            return nil
        }
        return value
    }

    private static func parseAttempt(fromCardId cardId: String) -> Int? {
        let parts = cardId.split(separator: ":")
        guard parts.count >= 4, parts[0] == "qa", let value = Int(parts[3]), value > 0 else {
            return nil
        }
        return value
    }
}
