import Foundation

public enum ProviderCliUpdateCheckStatus: String, Sendable, Equatable {
    case upToDate = "up_to_date"
    case updateAvailable = "update_available"
    case unsupportedInstallMethod = "unsupported_install_method"
    case unavailable = "unavailable"
    case checkOnHost = "check_on_host"

    public static func fromWire(
        _ raw: String?,
        newVersionAvailable: Bool?,
        latestVersion: String?
    ) -> Self {
        switch raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "up_to_date": return .upToDate
        case "update_available": return .updateAvailable
        case "unsupported_install_method": return .unsupportedInstallMethod
        case "unavailable": return .unavailable
        default:
            if newVersionAvailable == true { return .updateAvailable }
            if newVersionAvailable == false, let latest = latestVersion, !latest.isEmpty {
                return .upToDate
            }
            return .unavailable
        }
    }

    public static func fromMobileSummaryDisplayState(
        _ raw: String?,
        currentVersion: String?,
        latestVersion: String?
    ) -> Self {
        switch raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "up_to_date":
            guard let cur = currentVersion, !cur.isEmpty, let lat = latestVersion, !lat.isEmpty else {
                return .unavailable
            }
            return .upToDate
        case "update_available": return .updateAvailable
        case "unsupported_install_method": return .unsupportedInstallMethod
        case "unavailable", "updating": return .unavailable
        default: return .checkOnHost
        }
    }

    public var labelKo: String {
        switch self {
        case .upToDate: return "최신"
        case .updateAvailable: return "새 버전 있음"
        case .unsupportedInstallMethod: return "지원하지 않는 설치 방식"
        case .unavailable: return "새 판 확인 불가"
        case .checkOnHost: return "컴퓨터에서 확인"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .upToDate: return .done
        case .updateAvailable: return .needs
        case .unsupportedInstallMethod: return .failed
        case .unavailable, .checkOnHost: return .idle
        }
    }
}

public enum ProviderCliUpdatePhase: String, Sendable, Equatable {
    case idle
    case updating

    public static func fromWire(_ raw: String?) -> Self {
        raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "updating" ? .updating : .idle
    }
}

public enum ProviderCliUpdateOutcome: String, Sendable, Equatable {
    case updated
    case unchanged
    case failed
    case unknown

    public static func fromWire(_ raw: String?) -> Self {
        switch raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "updated": return .updated
        case "unchanged": return .unchanged
        case "failed": return .failed
        default: return .unknown
        }
    }

    public var labelKo: String {
        switch self {
        case .updated: return "업데이트됨"
        case .unchanged: return "최신 상태"
        case .failed: return "업데이트 실패"
        case .unknown: return "결과 확인 불가"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .updated: return .done
        case .unchanged: return .idle
        case .failed: return .failed
        case .unknown: return .needs
        }
    }
}

public enum ProviderCliPostUpdateCheckStatus: String, Sendable, Equatable {
    case passed
    case degraded
    case unverified

    public static func fromWire(_ raw: String?) -> Self {
        switch raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "passed": return .passed
        case "degraded": return .degraded
        default: return .unverified
        }
    }

    public var labelKo: String {
        switch self {
        case .passed: return "설치 후 확인 완료"
        case .degraded: return "일부 항목 확인 필요"
        case .unverified: return "설치 후 확인 미완료"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .passed: return .done
        case .degraded: return .needs
        case .unverified: return .idle
        }
    }
}

public struct ProviderCliAutoUpdateReadOnly: Sendable, Equatable {
    public let enabled: Bool
    public let effectiveEnabled: Bool
    public let eligible: Bool
    public let deferReason: String?
    public let nextEligibleAt: String?
    public let retryCount: Int
    public let maxRetries: Int
    public let autoPausedReason: String?

    public init(
        enabled: Bool = false,
        effectiveEnabled: Bool = false,
        eligible: Bool = false,
        deferReason: String? = nil,
        nextEligibleAt: String? = nil,
        retryCount: Int = 0,
        maxRetries: Int = 1,
        autoPausedReason: String? = nil
    ) {
        self.enabled = enabled
        self.effectiveEnabled = effectiveEnabled
        self.eligible = eligible
        self.deferReason = deferReason
        self.nextEligibleAt = nextEligibleAt
        self.retryCount = retryCount
        self.maxRetries = maxRetries
        self.autoPausedReason = autoPausedReason
    }

    public var badgeLabelKo: String {
        if let paused = autoPausedReason, !paused.isEmpty { return "일시 중지" }
        if effectiveEnabled { return "켜짐" }
        if enabled { return "켜짐 (비활성)" }
        return "꺼짐"
    }

    public var badgeTone: StatusTone {
        if let paused = autoPausedReason, !paused.isEmpty { return .needs }
        return effectiveEnabled ? .done : .idle
    }
}

public struct ProviderCliPostUpdateCheckSummary: Sendable, Equatable {
    public let status: ProviderCliPostUpdateCheckStatus
    public let issues: [String]

    public init(status: ProviderCliPostUpdateCheckStatus, issues: [String] = []) {
        self.status = status
        self.issues = issues
    }
}

public struct ProviderCliUpdateRecordSummary: Sendable, Equatable {
    public let startedAt: String
    public let finishedAt: String
    public let outcome: ProviderCliUpdateOutcome
    public let beforeVersion: String?
    public let afterVersion: String?
    public let exitCode: Int?
    public let detail: String
    public let trigger: String?
    public let targetVersion: String?
    public let outcomeDetail: String?
    public let failureClass: String?

    public init(
        startedAt: String,
        finishedAt: String,
        outcome: ProviderCliUpdateOutcome,
        beforeVersion: String? = nil,
        afterVersion: String? = nil,
        exitCode: Int? = nil,
        detail: String = "",
        trigger: String? = nil,
        targetVersion: String? = nil,
        outcomeDetail: String? = nil,
        failureClass: String? = nil
    ) {
        self.startedAt = startedAt
        self.finishedAt = finishedAt
        self.outcome = outcome
        self.beforeVersion = beforeVersion
        self.afterVersion = afterVersion
        self.exitCode = exitCode
        self.detail = detail
        self.trigger = trigger
        self.targetVersion = targetVersion
        self.outcomeDetail = outcomeDetail
        self.failureClass = failureClass
    }
}

public struct ProviderCliUpdateStatusSummary: Identifiable, Sendable, Equatable {
    public let provider: String
    public let displayName: String
    public let installed: Bool
    public let currentVersion: String?
    public let latestVersion: String?
    public let newVersionAvailable: Bool?
    public let checkStatus: ProviderCliUpdateCheckStatus
    public let latestPublishedAt: String?
    public let checkedAt: String?
    public let installMethod: String?
    public let phase: ProviderCliUpdatePhase
    public let lastUpdate: ProviderCliUpdateRecordSummary?
    public let afReinstallNeeded: Bool
    public let autoUpdate: ProviderCliAutoUpdateReadOnly?
    public let postUpdateCheck: ProviderCliPostUpdateCheckSummary?
    public let loadError: String?

    public var id: String { provider }

    public init(
        provider: String,
        displayName: String? = nil,
        installed: Bool,
        currentVersion: String? = nil,
        latestVersion: String? = nil,
        newVersionAvailable: Bool? = nil,
        checkStatus: ProviderCliUpdateCheckStatus = .unavailable,
        latestPublishedAt: String? = nil,
        checkedAt: String? = nil,
        installMethod: String? = nil,
        phase: ProviderCliUpdatePhase = .idle,
        lastUpdate: ProviderCliUpdateRecordSummary? = nil,
        afReinstallNeeded: Bool = false,
        autoUpdate: ProviderCliAutoUpdateReadOnly? = nil,
        postUpdateCheck: ProviderCliPostUpdateCheckSummary? = nil,
        loadError: String? = nil
    ) {
        self.provider = provider
        self.displayName = displayName ?? ProviderCliUpdateCopy.providerDisplayName(provider)
        self.installed = installed
        self.currentVersion = currentVersion
        self.latestVersion = latestVersion
        self.newVersionAvailable = newVersionAvailable
        self.checkStatus = checkStatus
        self.latestPublishedAt = latestPublishedAt
        self.checkedAt = checkedAt
        self.installMethod = installMethod
        self.phase = phase
        self.lastUpdate = lastUpdate
        self.afReinstallNeeded = afReinstallNeeded
        self.autoUpdate = autoUpdate
        self.postUpdateCheck = postUpdateCheck
        self.loadError = loadError
    }
}

public enum ProviderCliUpdateCopy {
    public static let readOnlyNoticeKo =
        "설치와 자동 업데이트 설정은 연결된 컴퓨터(웹 · Mac)에서만 관리합니다. 이 기기에서는 연결된 컴퓨터의 버전과 상태를 읽기 전용으로 확인합니다."

    public static func providerDisplayName(_ wire: String) -> String {
        switch wire.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "claude", "claude-code": return "Claude CLI"
        case "codex": return "Codex CLI"
        case "agy", "antigravity": return "Antigravity CLI"
        default: return wire
        }
    }

    public static func installMethodLabelKo(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        switch trimmed.lowercased() {
        case "native": return "공식 설치"
        case "npm": return "npm"
        case "homebrew", "brew": return "Homebrew"
        case "nix": return "Nix"
        case "snap": return "Snap"
        case "system_package": return "시스템 패키지"
        case "unknown": return "설치 방식 확인 불가"
        default: return trimmed
        }
    }

    public static func deferReasonLabelKo(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        switch trimmed.lowercased() {
        case "af_run_active": return "진행 중인 af 작업 종료 대기 (af_run_active)"
        case "provider_turn_running": return "실행 중인 대화 턴 종료 대기 (provider_turn_running)"
        case "approval_pending": return "승인 대기 중 (approval_pending)"
        case "auth_in_progress": return "공식 CLI 로그인 진행 중 (auth_in_progress)"
        case "state_unknown": return "작업 상태 확인 불가로 보류 (state_unknown)"
        case "release_soak_pending": return "배포 후 24시간 출시 대기 중 (release_soak_pending)"
        case "retry_backoff": return "일시 오류 후 24시간 재시도 대기 중 (retry_backoff)"
        case "host_boot_hold": return "호스트 보류 상태 (host_boot_hold)"
        case "estop_active": return "전체 정지 활성 (estop_active)"
        case "provider_disabled": return "프로바이더 꺼짐 (provider_disabled)"
        case "unsupported_install_method": return "지원하지 않는 설치 방식 (unsupported_install_method)"
        default: return "업데이트 보류 (\(trimmed))"
        }
    }

    public static func outcomeDetailLabelKo(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        switch trimmed.lowercased() {
        case "upgraded": return "버전 상향 확인"
        case "unchanged": return "버전 변경 없음"
        case "downgraded": return "버전 하향으로 실패 기록"
        case "binary_path_changed": return "실행 파일 경로 변경 감지"
        case "auth_or_source_error": return "인증·권한 또는 출처 검증 실패"
        case "transient_network": return "일시 네트워크 오류"
        case "timeout": return "설치 제한 시간 초과"
        case "estop_active": return "전체 정지로 중단"
        case "server_restarted": return "서버 재기동으로 결과 미확정"
        case "nonzero_exit": return "설치 명령 오류 종료"
        case "version_unparseable": return "설치 후 버전 해석 불가"
        default: return trimmed
        }
    }
}
