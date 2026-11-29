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

    public var deviceCatalogLabel: String {
        switch self {
        case .android: return "Pixel 7 AVD"
        case .ios: return "iPhone 16 Sim"
        }
    }
}

/// Canonical Korean labels and explanations for the 8 `판정 못 함` QA reason codes.
public enum QaBlockedReason: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case deviceUnavailable = "device_unavailable"
    case buildFailed = "build_failed"
    case installFailed = "install_failed"
    case bindingMismatch = "binding_mismatch"
    case requiredMissing = "required_missing"
    case noReport = "no_report"
    case interrupted = "interrupted"
    case infraError = "infra_error"

    public var titleKo: String {
        switch self {
        case .deviceUnavailable: return "기기 없음 · 미준비"
        case .buildFailed: return "빌드 실패"
        case .installFailed: return "설치 실패"
        case .bindingMismatch: return "결속 불일치"
        case .requiredMissing: return "필수 테스트 미실행 · 0개"
        case .noReport: return "리포트 없음"
        case .interrupted: return "실행 도중 중단"
        case .infraError: return "인프라 오류"
        }
    }

    public var descriptionKo: String {
        switch self {
        case .deviceUnavailable: return "가상 기기가 뜨지 않아 설치하지 못했습니다. 코드 판정이 아닙니다."
        case .buildFailed: return "후보 커밋이 빌드되지 않았습니다."
        case .installFailed: return "빌드한 앱을 기기에 설치하지 못했습니다."
        case .bindingMismatch: return "기기에 설치된 바이너리가 승인한 커밋·산출물과 다릅니다."
        case .requiredMissing: return "돌지 않은 필수 테스트가 있거나 목록이 비었습니다."
        case .noReport: return "실행은 끝났는데 결과 파일이 없습니다."
        case .interrupted: return "노드가 프로세스를 끝내고 기기를 반납한 뒤 보고했습니다."
        case .infraError: return "실행 환경 오류로 결과를 판정할 수 없습니다."
        }
    }

    public static func describe(code rawCode: String?) -> (titleKo: String, descriptionKo: String)? {
        guard let rawCode else { return nil }
        let normalized = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !normalized.isEmpty else { return nil }
        if let known = QaBlockedReason(rawValue: normalized) {
            return (known.titleKo, known.descriptionKo)
        }
        if normalized == "suite_mismatch" {
            return ("suite 불일치", "카탈로그 항목이 승인 당시와 달라졌습니다.")
        }
        return nil
    }
}

/// 6-link QA binary binding chain (`1 승인 → 2 체크아웃 → 3 빌드 → 4 설치 → 5 실행 → 6 대조`).
public struct QaBindingChain: Codable, Sendable, Equatable, Hashable {
    public enum LinkStatus: Sendable, Equatable {
        case matched
        case mismatched
        case missing
    }

    public struct LinkItem: Identifiable, Sendable, Equatable {
        public let index: Int
        public let titleKo: String
        public let value: String?
        public let status: LinkStatus

        public var id: Int { index }

        public var displayValue: String {
            guard let value, !value.isEmpty else { return "—" }
            if index <= 2 {
                return String(value.prefix(7))
            }
            if index <= 4 {
                return String(value.prefix(12))
            }
            return value
        }
    }

    public let approvedSha: String?
    public let checkoutSha: String?
    public let builtSha: String?
    public let installedSha: String?
    public let runId: String?
    public let matched: Bool

    public init(
        approvedSha: String? = nil,
        checkoutSha: String? = nil,
        builtSha: String? = nil,
        installedSha: String? = nil,
        runId: String? = nil,
        matched: Bool = false
    ) {
        self.approvedSha = approvedSha
        self.checkoutSha = checkoutSha
        self.builtSha = builtSha
        self.installedSha = installedSha
        self.runId = runId
        self.matched = matched
    }

    public func links(reasonCode: String? = nil) -> [LinkItem] {
        let checkoutMismatch = Self.shasDiffer(approvedSha, checkoutSha)
        let builtMismatch = Self.shasDiffer(approvedSha, builtSha)
        let normalizedReason = reasonCode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isNonBindingReason = normalizedReason == QaBlockedReason.requiredMissing.rawValue
            || normalizedReason == QaBlockedReason.noReport.rawValue
            || normalizedReason == QaBlockedReason.interrupted.rawValue
            || normalizedReason == QaBlockedReason.infraError.rawValue
        let installMismatch = Self.hasValue(installedSha) && !matched && !isNonBindingReason

        return [
            LinkItem(
                index: 1,
                titleKo: "승인",
                value: approvedSha,
                status: Self.hasValue(approvedSha) ? .matched : .missing
            ),
            LinkItem(
                index: 2,
                titleKo: "체크아웃",
                value: checkoutSha,
                status: checkoutMismatch ? .mismatched : (Self.hasValue(checkoutSha) ? .matched : .missing)
            ),
            LinkItem(
                index: 3,
                titleKo: "빌드",
                value: builtSha,
                status: builtMismatch ? .mismatched : (Self.hasValue(builtSha) ? .matched : .missing)
            ),
            LinkItem(
                index: 4,
                titleKo: "설치",
                value: installedSha,
                status: !Self.hasValue(installedSha) ? .missing : (installMismatch ? .mismatched : .matched)
            ),
            LinkItem(
                index: 5,
                titleKo: "실행",
                value: runId,
                status: Self.hasValue(runId) ? .matched : .missing
            ),
            LinkItem(
                index: 6,
                titleKo: "대조",
                value: matched ? "일치" : "불일치",
                status: matched ? .matched : .mismatched
            )
        ]
    }

    public static func shasDiffer(_ lhs: String?, _ rhs: String?) -> Bool {
        guard let lhs, let rhs, hasValue(lhs), hasValue(rhs) else { return false }
        let a = lhs.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let b = rhs.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return !(a == b || a.hasPrefix(b) || b.hasPrefix(a))
    }

    private static func hasValue(_ value: String?) -> Bool {
        guard let value else { return false }
        return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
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
    public let reasonCode: String?
    public let bindingChain: QaBindingChain?
    public let isAfRunDone: Bool

    public var id: String { "\(requestId):\(platform.rawValue):\(attempt)" }

    public var effectiveReasonCode: String? {
        reasonCode ?? result?.code
    }

    public var blockedReasonDescription: (titleKo: String, descriptionKo: String)? {
        QaBlockedReason.describe(code: effectiveReasonCode)
    }

    public func resolvedBindingChain(approvedCommitSha: String) -> QaBindingChain? {
        if let bindingChain {
            return bindingChain
        }
        guard let result else { return nil }
        let commitMatched = !QaBindingChain.shasDiffer(approvedCommitSha, result.builtCommitSha)
        return QaBindingChain(
            approvedSha: approvedCommitSha,
            checkoutSha: result.builtCommitSha,
            builtSha: result.builtCommitSha,
            installedSha: result.installedSha256,
            runId: result.appQaRunId,
            matched: result.isBinaryBindingMatched && commitMatched
        )
    }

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
        artifacts: [QaArtifact] = [],
        reasonCode: String? = nil,
        bindingChain: QaBindingChain? = nil
    ) {
        self.requestId = requestId
        self.platform = platform
        self.attempt = attempt
        self.state = state
        self.cause = cause
        self.cancelRequestedAt = cancelRequestedAt
        self.result = result
        self.artifacts = artifacts
        self.reasonCode = reasonCode
        self.bindingChain = bindingChain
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
    public let participants: [String]?
    public let requestedByBotId: String?
    public let botNote: String?
    public let discardedAt: String?
    public let nodeOnline: Bool?
    public let isAfRunDone: Bool

    public var id: String { requestId }

    public var shortCommitSha: String { String(commitSha.prefix(7)) }
    public var shortPayloadSha: String { String(payloadSha256.prefix(12)) }
    public var isDiscarded: Bool {
        guard let discardedAt else { return false }
        return !discardedAt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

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
        attempts: [QaAttempt] = [],
        participants: [String]? = nil,
        requestedByBotId: String? = nil,
        botNote: String? = nil,
        discardedAt: String? = nil,
        nodeOnline: Bool? = nil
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
        self.participants = participants
        self.requestedByBotId = requestedByBotId
        self.botNote = botNote
        self.discardedAt = discardedAt
        self.nodeOnline = nodeOnline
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

    public func approvalFacts(participantsLabel: String = "참여자") -> [(label: String, value: String)] {
        var rows: [(label: String, value: String)] = [
            ("실행", "\(afRun) · \(cardKey)"),
            ("커밋", shortCommitSha),
            ("Suite", "\(suiteId) \(suiteVersion)"),
            ("기기", requiredPlatforms.map(\.deviceCatalogLabel).joined(separator: " · ")),
            ("요청 해시", shortPayloadSha)
        ]
        if let participants, !participants.isEmpty {
            rows.append((participantsLabel, participants.joined(separator: ", ")))
        }
        return rows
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
            attempts: nextAttempts,
            participants: participants,
            requestedByBotId: requestedByBotId,
            botNote: botNote,
            discardedAt: discardedAt,
            nodeOnline: nodeOnline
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

/// Discovered simulator or device descriptor reported by `GET /api/qa/nodes` (`O7`).
public struct QaNodeSimulator: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let name: String
    public let platform: String
    public let udidOrAvd: String
    public let state: String

    public var id: String { "\(platform):\(udidOrAvd):\(name)" }

    public init(name: String, platform: String, udidOrAvd: String, state: String) {
        self.name = name
        self.platform = platform
        self.udidOrAvd = udidOrAvd
        self.state = state
    }

    public var platformDisplayName: String {
        switch platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "ios": return "iOS"
        case "android": return "Android"
        default: return platform
        }
    }

    public var stateLabelKo: String {
        switch state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "booted", "running", "online":
            return "실행 중"
        case "ready", "available", "idle":
            return "준비됨"
        case "shutdown", "offline", "stopped":
            return "꺼짐"
        default:
            return state.isEmpty ? "미확인" : state
        }
    }

    public var isReadyOrBooted: Bool {
        let lower = state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return lower == "booted" || lower == "running" || lower == "online" || lower == "ready" || lower == "available"
    }
}

/// Registered Mac QA runner node summary with discovered simulators (`GET /api/qa/nodes`, `O7`).
public struct QaNodeSummary: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let nodeId: String
    public let label: String
    public let platforms: [String]
    public let projectIds: [String]
    public let state: String
    public let online: Bool
    public let simulators: [QaNodeSimulator]

    public var id: String { nodeId }

    public init(
        nodeId: String,
        label: String,
        platforms: [String] = [],
        projectIds: [String] = [],
        state: String = "active",
        online: Bool = true,
        simulators: [QaNodeSimulator] = []
    ) {
        self.nodeId = nodeId
        self.label = label
        self.platforms = platforms
        self.projectIds = projectIds
        self.state = state
        self.online = online
        self.simulators = simulators
    }
}

/// Snapshot of all registered QA nodes (`GET /api/qa/nodes`, `O7`).
public struct QaNodesSnapshot: Codable, Sendable, Equatable, Hashable {
    public let nodes: [QaNodeSummary]
    public let anyOnline: Bool

    public init(nodes: [QaNodeSummary] = [], anyOnline: Bool = true) {
        self.nodes = nodes
        self.anyOnline = anyOnline
    }
}
