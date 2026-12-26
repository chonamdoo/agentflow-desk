import Foundation

/// Operating mode of a headless Cloud Desk host managed by the boot guard (§7.4).
public enum HostMode: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case normal = "normal"
    case bootHold = "boot-hold"
    case quarantine = "quarantine"
    case adopting = "adopting"

    public var labelKo: String {
        switch self {
        case .normal: return "정상"
        case .bootHold: return "재개 대기"
        case .quarantine: return "격리됨"
        case .adopting: return "복원 진행 중"
        }
    }

    public var tone: StatusTone {
        switch self {
        case .normal: return .done
        case .bootHold: return .needs
        case .quarantine, .adopting: return .failed
        }
    }
}

/// Wire response for `GET /api/host/status`.
public struct HostStatus: Codable, Sendable, Equatable, Hashable {
    public let mode: HostMode
    public let headlessHost: Bool
    public let canResume: Bool
    public let instanceId: String
    public let desktopConnected: Bool?
    public let qaNodeOnline: Bool?
    public let activeRunCount: Int?
    public let hostResources: HostResourcesSnapshot?
    public let servers: [HostLocalServer]?

    public init(
        mode: HostMode,
        headlessHost: Bool,
        canResume: Bool,
        instanceId: String,
        desktopConnected: Bool? = nil,
        qaNodeOnline: Bool? = nil,
        activeRunCount: Int? = nil,
        hostResources: HostResourcesSnapshot? = nil,
        servers: [HostLocalServer]? = nil
    ) {
        self.mode = mode
        self.headlessHost = headlessHost
        self.canResume = canResume
        self.instanceId = instanceId
        self.desktopConnected = desktopConnected
        self.qaNodeOnline = qaNodeOnline
        self.activeRunCount = activeRunCount
        self.hostResources = hostResources
        self.servers = servers
    }
}

/// Wire response for `POST /api/host/resume`.
public struct HostResumeResponse: Codable, Sendable, Equatable, Hashable {
    public let ok: Bool
    public let mode: HostMode
    public let restarting: Bool

    public init(ok: Bool, mode: HostMode, restarting: Bool) {
        self.ok = ok
        self.mode = mode
        self.restarting = restarting
    }
}

public struct HostModeState: Sendable, Equatable {
    public var status: HostStatus?
    public var sessionScope: MobileScope?
    public var isDesktopDisconnected: Bool
    public var isLoading: Bool
    public var isResuming: Bool
    public var restartingNotice: Bool
    public var errorMessage: String?
    public var refusalCode: String?

    public init(
        status: HostStatus? = nil,
        sessionScope: MobileScope? = nil,
        isDesktopDisconnected: Bool? = nil,
        isLoading: Bool = false,
        isResuming: Bool = false,
        restartingNotice: Bool = false,
        errorMessage: String? = nil,
        refusalCode: String? = nil
    ) {
        self.status = status
        self.sessionScope = sessionScope
        self.isDesktopDisconnected = isDesktopDisconnected ?? (status?.desktopConnected == false)
        self.isLoading = isLoading
        self.isResuming = isResuming
        self.restartingNotice = restartingNotice
        self.errorMessage = errorMessage
        self.refusalCode = refusalCode
    }

    public var showsBootHoldBanner: Bool {
        status?.mode == .bootHold
    }

    /// Only owner sessions (`mobile:standard`) see and trigger `boot-hold` Resume.
    public var canShowResumeButton: Bool {
        guard let status else { return false }
        return status.mode == .bootHold && status.canResume && sessionScope == .standard
    }

    /// Serve is offline in `quarantine` and `adopting` modes (§3.4, §7.4).
    public var showsQuarantineNotice: Bool {
        status?.mode == .quarantine || status?.mode == .adopting
    }

    /// `m-remote-alive`: VM, phone, and QA node remain connected while only the Mac desktop tunnel is down.
    public var showsRemoteAlive: Bool {
        !showsQuarantineNotice && isDesktopDisconnected
    }
}

public enum HostModeIntent: Sendable, Equatable {
    case updateScope(MobileScope?)
    case resetForConnectionChange
    case setDesktopDisconnected(Bool)
    case load
    case statusLoaded(HostStatus)
    case loadFailed(code: String?, message: String)
    case resume
    case resumeSucceeded(HostResumeResponse)
    case resumeFailed(code: String?, message: String)
    case clearNotice
}

public enum HostModeEffect: Sendable, Equatable {
    case fetchHostStatus
    case resumeHost
}

public struct HostModeReducer: MviReducer {
    public init() {}

    public func reduce(
        state: HostModeState,
        intent: HostModeIntent
    ) -> ReduceResult<HostModeState, HostModeEffect> {
        var next = state
        switch intent {
        case .updateScope(let scope):
            next.sessionScope = scope
            return ReduceResult(state: next)

        case .resetForConnectionChange:
            return ReduceResult(state: HostModeState(sessionScope: next.sessionScope))

        case .setDesktopDisconnected(let disconnected):
            next.isDesktopDisconnected = disconnected
            return ReduceResult(state: next)

        case .load:
            next.isLoading = true
            next.errorMessage = nil
            next.refusalCode = nil
            return ReduceResult(state: next, effects: [.fetchHostStatus])

        case .statusLoaded(let status):
            next.isLoading = false
            next.status = status
            if let desktopConnected = status.desktopConnected {
                next.isDesktopDisconnected = !desktopConnected
            }
            next.errorMessage = nil
            next.refusalCode = nil
            if status.mode == .normal {
                next.restartingNotice = false
            }
            return ReduceResult(state: next)

        case .loadFailed(let code, let message):
            next.isLoading = false
            next.refusalCode = code
            next.errorMessage = code.map { UserFacingCopy.refusalMessageKo(code: $0, fallback: message) } ?? message
            return ReduceResult(state: next)

        case .resume:
            guard next.sessionScope == .standard else {
                next.refusalCode = "mobile_scope_denied"
                next.errorMessage = UserFacingCopy.refusalMessageKo(code: "mobile_scope_denied", fallback: "")
                return ReduceResult(state: next)
            }
            guard next.canShowResumeButton, !next.isResuming else {
                return ReduceResult(state: next)
            }
            next.isResuming = true
            next.errorMessage = nil
            next.refusalCode = nil
            return ReduceResult(state: next, effects: [.resumeHost])

        case .resumeSucceeded(let response):
            next.isResuming = false
            next.restartingNotice = response.restarting
            if let current = next.status {
                next.status = HostStatus(
                    mode: response.mode,
                    headlessHost: current.headlessHost,
                    canResume: response.mode == .bootHold,
                    instanceId: current.instanceId,
                    desktopConnected: current.desktopConnected,
                    qaNodeOnline: current.qaNodeOnline,
                    activeRunCount: current.activeRunCount,
                    hostResources: current.hostResources,
                    servers: current.servers
                )
            }
            next.errorMessage = nil
            next.refusalCode = nil
            return ReduceResult(state: next)

        case .resumeFailed(let code, let message):
            next.isResuming = false
            next.refusalCode = code
            next.errorMessage = code.map { UserFacingCopy.refusalMessageKo(code: $0, fallback: message) } ?? message
            return ReduceResult(state: next)

        case .clearNotice:
            next.errorMessage = nil
            next.refusalCode = nil
            next.restartingNotice = false
            return ReduceResult(state: next)
        }
    }
}

/// Stop/abort handoff copy that keeps exit code 75 (`remote_unreachable`) strictly unknown.
public enum RemoteStopHandoffCopy {
    public struct Banner: Sendable, Equatable {
        public let title: String
        public let detail: String
        public let tone: StatusTone

        public init(title: String, detail: String, tone: StatusTone) {
            self.title = title
            self.detail = detail
            self.tone = tone
        }
    }

    public static func banner(forExitCode exitCode: Int) -> Banner {
        switch AfExitCode(rawValue: exitCode) {
        case .remoteUnreachable?:
            return Banner(
                title: "접수 여부 미확인",
                detail: "원격 호스트와 연결이 끊어져 중단 접수 여부를 확인하지 못했습니다. 연결이 돌아오면 최신 상태를 다시 확인하세요.",
                tone: .needs
            )
        case .cleanupPending?:
            return Banner(
                title: "접수됨 · 정리 남음",
                detail: "중단 요청이 접수되었으며 남은 정리와 기록을 이어서 처리합니다.",
                tone: .needs
            )
        case .completed?:
            return Banner(
                title: "요청 처리됨",
                detail: "서버 응답이 도착했습니다. 최신 카드 상태는 다음 스냅숏에서 반영됩니다.",
                tone: .done
            )
        case .refused?, .busy?:
            return Banner(
                title: "이번 요청 거절됨",
                detail: "요청한 작업은 실행되지 않았습니다. 잠시 후 상태를 확인하고 다시 시도하세요.",
                tone: .refusal
            )
        case .error?, .configError?, nil:
            return Banner(
                title: "요청을 완료하지 못했습니다",
                detail: "데스크톱이나 터미널에서 대상 실행의 상태를 직접 확인해 주세요.",
                tone: .failed
            )
        }
    }
}
